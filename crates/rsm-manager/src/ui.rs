//! Main `eframe::App` and modern dark rally-motorsport UI for RSM Stage Manager.

use std::cmp::Ordering;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use egui::{
    Align, Color32, ColorImage, CornerRadius, Frame, Key, Layout, Margin, Modifiers, Pos2, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2,
};
use rsm_core::approval::StageChannel;
use rsm_core::fixed_block::{self, creator_line_str, kofi_cta_str, kofi_qr_png_bytes, kofi_url_str};
use rsm_core::game::{detect_acr_install, find_running_acr_process, scan_mods_dir};
use rsm_core::journal::OperationKind;
use rsm_core::manager::{available_disk_space, inspect_pack_file, InspectedPack, StageManager};
use rsm_core::pack::{
    peek_rsmstage, read_contact_sheet_from_rsmstage, read_manifest_from_rsmstage,
    read_menu_card_from_rsmstage, BuildNumber, PackKind, PackPeek,
};
use rsm_core::verify_cache::{PackFingerprint, VerifyCache};
use rsm_core::signing::SignatureStatus;
use rsm_core::TerrainAccuracy;
use rsm_registry::{MenuCard, SurfacePreset};

use crate::catalog::{
    download_and_verify_catalog_stage, load_cached_community_catalog, refresh_community_catalog,
    CatalogInstallStatus, CatalogStageView, CatalogTrustBadge, CommunityCatalogSnapshot,
};
use crate::deeplink::{is_uri_cli_arg, parse_cli_deep_link, DeepLinkAction};

use crate::settings::{
    app_data_dir, cached_versions_path, check_all_updates, load_settings, logs_dir, open_folder,
    open_https_url, refresh_versions_feed_to_path, save_settings, settings_path, AppSettings,
    COMMUNITY_STAGES_URL,
};
use crate::state::{
    format_gb, ActionPreviewView, AppViewState, BrokenPackView, ForeignStageView,
    JournalRecoveryView, LegacyConflictView, ModConflictBanner, OpeningPackView, OpeningPhase,
    PeekSummary, PreviewFileRow, ProgressView, RebuildPromptView, ScreenState, StageRowView,
    SuccessBanner, UnsupportedVersionBanner, VersionChangeKind,
};
use crate::theme::{
    compact_button, draw_dashed_rect, draw_drop_arrow, draw_tick, draw_tricolour_bar, font_black,
    font_extrabold, font_mono, font_mono_bold, font_regular, install_fonts_and_style,
    primary_button, render_clickable_pill, render_pill, secondary_button, surface_colors, ALERT_BG,
    ALERT_BORDER, ALERT_FG, AMBER_BG, AMBER_BORDER, AMBER_FG, BG_BASE, BG_SIDEBAR, BG_STRIP,
    BG_TOPBAR, BORDER_STRONG, BORDER_SUBTLE, GOLD, GOLD_BORDER, GOLD_DARK, GOLD_SUBTLE_BG, INFO_BG,
    INFO_BORDER, INFO_FG, OK_BG, OK_BORDER, OK_FG, PURE_WHITE, STATUS_OK, SURFACE_CARD,
    SURFACE_ELEVATED, SURFACE_INSET, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
use crate::updater::{
    check_for_update, download_and_stage_update, launch_update_swap_helper, resolve_manifest_url,
    StagedUpdate, UpdateCheckOutcome, UpdateManifest, DOWNLOAD_PAGE_URL,
};

pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/rsm_manager_icon.png");

pub const RIGHT_RAIL_WIDTH: f32 = 224.0;
/// Stage card: fixed width of the right action column (REMOVE button) and of the wider legacy
/// action (BACKUP LEGACY), the gap between the info column and the action column, and the
/// smallest info column width before the card stops shrinking.
const STAGE_CARD_ACTION_W: f32 = 96.0;
const STAGE_CARD_LEGACY_ACTION_W: f32 = 136.0;
const STAGE_CARD_COL_GAP: f32 = 16.0;
const STAGE_CARD_MIN_INFO_W: f32 = 200.0;
pub const TOP_BAR_HEIGHT: f32 = 52.0;
pub const PATH_STRIP_HEIGHT: f32 = 36.0;
pub const ACTION_FOOTER_HEIGHT: f32 = 64.0;
/// Exact 3x integer multiple of the 33-module QR grid (`33 * 3 = 99 px` from `264x264` = `33 * 8`):
/// crisp nearest-neighbor modules, 100% phone & `rqrr` scannable, compact & non-invasive.
const QR_DISPLAY_PX: f32 = 99.0;
/// First-frame estimate of the Support card height (replaced by the measured height next frame).
const KOFI_CARD_EST_H: f32 = 232.0;
/// Smallest height kept for the storage card area above the pinned Support card.
const RAIL_STORAGE_MIN_H: f32 = 60.0;

enum WorkerOutcome {
    InstallOk {
        banner: SuccessBanner,
        warnings: Vec<String>,
        open_next_queued: bool,
    },
    RemoveOk {
        stage_name: String,
    },
    RebuildOk {
        banner: SuccessBanner,
        warnings: Vec<String>,
    },
    LegacyConflict {
        pack_path: PathBuf,
        stage_desc: String,
    },
    UnsupportedGame,
    BrokenPack {
        file_name: String,
        reason: String,
        is_signature_tampered: bool,
    },
    RecipeToolsNeeded {
        stage_name: String,
        guidance: String,
        tools_dir: PathBuf,
    },
    CatalogOpenPreview(PathBuf),
    ErrorNote(String),
}

enum WorkerEvent {
    Progress(ProgressView),
    Finished(WorkerOutcome),
}

/// Messages from the "open a pack" worker (0.1.3: nothing heavy runs on the UI thread).
enum OpenEvent {
    /// Quick look done (~1 ms): card data, picture decoded off the UI thread.
    Peek(Box<PackPeek>, Option<Arc<ColorImage>>),
    PeekFailed(rsm_core::RsmError),
    Progress { done: u64, total: u64 },
    /// Full check finished. `from_cache` = same file (path, size, date) passed before.
    Checked {
        result: rsm_core::Result<InspectedPack>,
        from_cache: bool,
    },
}

/// Worker body for opening a pack: quick look first, then the verified-pack cache, then the
/// full check with throttled progress. Never touches the game folder.
fn run_open_worker(
    pack_path: &Path,
    cache: Option<&VerifyCache>,
    cancel: &AtomicBool,
    tx: &mpsc::Sender<OpenEvent>,
) {
    let fingerprint = PackFingerprint::of(pack_path).ok();
    match peek_rsmstage(pack_path) {
        Ok(peek) => {
            let img = peek.card_image.as_deref().and_then(decode_card_image);
            let _ = tx.send(OpenEvent::Peek(Box::new(peek), img));
        }
        Err(e) => {
            let _ = tx.send(OpenEvent::PeekFailed(e));
            return;
        }
    }
    if cancel.load(AtomicOrdering::Relaxed) {
        let _ = tx.send(OpenEvent::Checked {
            result: Err(rsm_core::RsmError::Cancelled),
            from_cache: false,
        });
        return;
    }
    if let (Some(cache), Some(fp)) = (cache, &fingerprint) {
        if let Some(hit) = cache.lookup(fp) {
            let _ = tx.send(OpenEvent::Checked {
                result: Ok(hit),
                from_cache: true,
            });
            return;
        }
    }
    let last_sent = std::sync::Mutex::new(Instant::now() - std::time::Duration::from_secs(1));
    let progress_tx = std::sync::Mutex::new(tx.clone());
    let result = inspect_pack_file(pack_path, &|done, total| {
        if cancel.load(AtomicOrdering::Relaxed) {
            return false;
        }
        if let Ok(mut last) = last_sent.lock() {
            if last.elapsed().as_millis() >= 40 || done >= total {
                *last = Instant::now();
                if let Ok(t) = progress_tx.lock() {
                    let _ = t.send(OpenEvent::Progress { done, total });
                }
            }
        }
        true
    });
    if let (Some(cache), Ok(inspected), Some(fp)) = (cache, &result, &fingerprint) {
        let _ = cache.store(pack_path, fp, inspected);
    }
    let _ = tx.send(OpenEvent::Checked {
        result,
        from_cache: false,
    });
}

/// Biggest card picture decoded for the preview (pixels per side); larger ones are skipped.
const MAX_CARD_IMAGE_SIDE: u32 = 4096;

fn decode_card_image(bytes: &[u8]) -> Option<Arc<ColorImage>> {
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let (w, h) = reader.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > MAX_CARD_IMAGE_SIDE || h > MAX_CARD_IMAGE_SIDE {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_CARD_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_CARD_IMAGE_SIDE);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(Arc::new(ColorImage::from_rgba_unmultiplied(size, img.as_raw())))
}

fn format_short_version(label: Option<&str>, bn: &str) -> String {
    let short_b = bn.split('-').next().unwrap_or(bn);
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(l) if l.starts_with('v') || l.starts_with('V') => format!("{l} ({short_b})"),
        Some(l) => format!("v{l} ({short_b})"),
        None => bn.to_string(),
    }
}

fn format_full_version(label: Option<&str>, bn: &str) -> String {
    match label.map(str::trim).filter(|s| !s.is_empty()) {
        Some(l) if l.starts_with('v') || l.starts_with('V') => format!("{l} \u{00b7} {bn}"),
        Some(l) => format!("v{l} \u{00b7} {bn}"),
        None => bn.to_string(),
    }
}

/// Plain words for a rejected pack: (what is wrong, what to do). The exact technical reason is
/// still shown below it.
pub fn plain_words_for_pack_error(technical: &str) -> (&'static str, &'static str) {
    let t = technical.to_ascii_lowercase();
    if t.contains("signature") {
        (
            "The pack's maker signature does not match its contents: it was changed after it was signed.",
            "Do not install it. Download the pack again from the maker's own page.",
        )
    } else if t.contains("revoked") {
        (
            "This exact pack was withdrawn by Rally Studio Maker (it is on the revoked list).",
            "Get the newest version of the stage from the maker.",
        )
    } else if t.contains("size mismatch") {
        (
            "The pack is incomplete: a file inside it is shorter or longer than it should be. Usually the download stopped early.",
            "Download the pack again and wait until the download is fully finished.",
        )
    } else if t.contains("integrity check failed") || t.contains("checksum") || t.contains("invalid checksum") {
        (
            "A file inside the pack is damaged: its contents do not match the fingerprint the maker recorded.",
            "Download the pack again. If it happens again, tell the maker.",
        )
    } else if t.contains("archive entry mismatch") || t.contains("missing") {
        (
            "The pack is missing a file it needs, or holds a file it should not.",
            "Download the pack again, or ask the maker for a fixed build.",
        )
    } else if t.contains("zip") || t.contains("invalid manifest") || t.contains("json error") {
        (
            "This file is not a complete stage pack: it could not be opened as one.",
            "Check that you picked the .rsmstage file itself, then download it again.",
        )
    } else if t.contains("sandbox") || t.contains("unsafe") || t.contains("disallowed") {
        (
            "The pack contains files a stage pack is not allowed to carry, so it is blocked for your game's safety.",
            "Do not install it. Contact the maker.",
        )
    } else if t.contains("i/o error") {
        (
            "The file could not be read. It may have been moved, renamed or still be downloading.",
            "Check the file is fully downloaded, then open it again.",
        )
    } else {
        (
            "The pack did not pass the Manager's safety checks.",
            "Download the pack again, or ask the maker for a fixed build.",
        )
    }
}

pub struct RsmManagerApp {
    pub state: AppViewState,
    pub settings: AppSettings,
    pub last_confirm_button_rect: Option<Rect>,
    pub last_main_scroll_offset_y: f32,
    qr_texture: Option<TextureHandle>,
    app_icon_texture: Option<TextureHandle>,
    contact_sheet_textures: BTreeMap<String, TextureHandle>,
    contact_sheet_modal: Option<(String, String, String, Vec<u8>)>,
    fonts_installed: bool,
    headless_mode: bool,
    pending_pack_queue: VecDeque<PathBuf>,
    worker_rx: Option<Receiver<WorkerEvent>>,
    catalog_refresh_rx: Option<Receiver<CommunityCatalogSnapshot>>,
    /// Running "open a pack" worker.
    open_rx: Option<Receiver<OpenEvent>>,
    open_cancel: Option<Arc<AtomicBool>>,
    open_path: Option<PathBuf>,
    open_started: Option<Instant>,
    verify_cache: Option<VerifyCache>,
    last_open_from_cache: bool,
    manager_update_check_rx: Option<Receiver<(bool, UpdateCheckOutcome)>>,
    manager_update_apply_rx: Option<Receiver<Result<StagedUpdate, String>>>,
}

fn is_rsmstage_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("rsmstage"))
            .unwrap_or(false)
}

fn canonical_dedup_key(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_ascii_lowercase()
}

fn surface_label_from_card(card: &MenuCard) -> Option<String> {
    let preset = card
        .surface
        .or(card.location.surface)
        .or_else(|| card.variants.first().and_then(|v| v.surface))
        .or_else(|| {
            card.variants
                .first()
                .and_then(|v| SurfacePreset::infer_from_template(&v.surface_template_row))
        })
        .or_else(|| SurfacePreset::infer_from_template(&card.location.template_row))?;
    let lbl = match preset {
        SurfacePreset::Tarmac => "TARMAC",
        SurfacePreset::Gravel => "GRAVEL",
        SurfacePreset::Snow => "SNOW",
    };
    Some(lbl.to_string())
}

fn compact_display_path(path: &Path, max_chars: usize) -> String {
    let full = path.display().to_string();
    if full.chars().count() <= max_chars {
        return full;
    }
    let parts: Vec<&str> = full.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    if parts.len() >= 3 {
        let candidate = format!("{}\\...\\{}", parts[0], parts[parts.len() - 1]);
        if candidate.chars().count() <= max_chars {
            return candidate;
        }
    }
    let tail_len = max_chars.saturating_sub(4);
    let tail: String = full
        .chars()
        .rev()
        .take(tail_len)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("...{tail}")
}

/// Discover `*.rsmstage` packs passed via CLI arguments (explicit) and sitting beside `rsm-manager.exe` (auto).
/// Returns `(cli_packs, beside_exe_packs)` deduplicated with CLI packs taking priority.
pub fn discover_startup_packs(
    cli_args: &[String],
    exe_dir: Option<&Path>,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut seen = std::collections::BTreeSet::new();
    let mut cli_packs = Vec::new();
    let mut beside_packs = Vec::new();

    for (idx, arg) in cli_args.iter().enumerate().skip(1) {
        if arg.starts_with('-') || is_uri_cli_arg(cli_args, idx) {
            continue;
        }
        let p = PathBuf::from(arg);
        if is_rsmstage_file(&p) && seen.insert(canonical_dedup_key(&p)) {
            cli_packs.push(p);
        }
    }

    if let Some(dir) = exe_dir {
        if let Ok(rd) = std::fs::read_dir(dir) {
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| is_rsmstage_file(p))
                .collect();
            found.sort_by(|a, b| {
                a.file_name()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .cmp(&b.file_name().unwrap_or_default().to_ascii_lowercase())
            });
            for p in found {
                if seen.insert(canonical_dedup_key(&p)) {
                    beside_packs.push(p);
                }
            }
        }
    }

    (cli_packs, beside_packs)
}

impl RsmManagerApp {
    /// Construct a live interactive application instance (runs startup self-check + ACR auto-detection).
    #[allow(dead_code)]
    pub fn new_live() -> Self {
        let args: Vec<String> = std::env::args().collect();
        Self::new_live_with_args(&args)
    }

    /// Construct a live interactive instance and auto-queue any `*.rsmstage` files from CLI args
    /// or sitting beside `rsm-manager.exe` directly into Action Preview for 2-click install UX.
    pub fn new_live_with_args(cli_args: &[String]) -> Self {
        let settings = load_settings();
        let mut app = Self {
            state: AppViewState::default(),
            settings,
            last_confirm_button_rect: None,
            last_main_scroll_offset_y: 0.0,
            qr_texture: None,
            app_icon_texture: None,
            contact_sheet_textures: BTreeMap::new(),
            contact_sheet_modal: None,
            fonts_installed: false,
            headless_mode: false,
            pending_pack_queue: VecDeque::new(),
            worker_rx: None,
            catalog_refresh_rx: None,
            open_rx: None,
            open_cancel: None,
            open_path: None,
            open_started: None,
            verify_cache: Some(VerifyCache::new(&app_data_dir())),
            last_open_from_cache: false,
            manager_update_check_rx: None,
            manager_update_apply_rx: None,
        };

        if let Err(err) = fixed_block::verify_fixed_block() {
            app.state.screen = ScreenState::SelfCheckFailed {
                reason: err.to_string(),
            };
            return app;
        }

        // Load cached community catalog immediately (instant offline startup),
        // then run non-blocking background HTTPS refresh of /api/stages + /trust/catalog.json(.sig)
        // + versions.json (zero telemetry; falls back cleanly offline).
        let trust_dir = app_data_dir().join("trust");
        app.state.catalog = load_cached_community_catalog(&trust_dir);
        app.start_catalog_refresh();
        app.start_manager_update_check(false);

        app.refresh_from_disk();

        // Handle optional `rsm-manager://install/<stage_id>` deep-link: opens straight to
        // that verified catalog stage with explicit user confirmation before downloading.
        match parse_cli_deep_link(cli_args) {
            Ok(Some(DeepLinkAction::InstallStage { stage_id })) => {
                app.state.deep_link_stage_id = Some(stage_id);
                if matches!(app.state.screen, ScreenState::StageList) {
                    app.state.screen = ScreenState::CatalogBrowser;
                }
            }
            Err(e) => {
                app.state.status_note = Some(format!("Invalid deep-link URI: {e}"));
            }
            Ok(None) => {}
        }

        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let (cli_packs, beside_packs) = discover_startup_packs(cli_args, exe_dir.as_deref());
        if app.state.deep_link_stage_id.is_none() {
            app.enqueue_startup_packs(cli_packs, beside_packs);
        }
        app
    }

    fn start_catalog_refresh(&mut self) {
        if self.headless_mode || self.catalog_refresh_rx.is_some() {
            return;
        }
        let trust_dir = app_data_dir().join("trust");
        let versions_dest = cached_versions_path();
        let (refresh_tx, refresh_rx) = mpsc::channel();
        self.catalog_refresh_rx = Some(refresh_rx);
        self.state.catalog_loading = true;
        thread::spawn(move || {
            let snapshot = refresh_community_catalog(&trust_dir);
            let _ = refresh_versions_feed_to_path(&versions_dest);
            let _ = refresh_tx.send(snapshot);
        });
    }

    fn start_manager_update_check(&mut self, manual: bool) {
        if self.headless_mode || self.manager_update_check_rx.is_some() || self.state.manager_update_applying {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.manager_update_check_rx = Some(rx);
        self.state.manager_update_checking = true;
        if manual {
            self.state.manager_update_dismissed = false;
            self.state.manager_update_error = None;
            self.state.manager_update_status = Some("Checking for Stage Manager updates...".to_string());
        }
        thread::spawn(move || {
            let outcome = check_for_update();
            let _ = tx.send((manual, outcome));
        });
    }

    fn start_manager_update_apply(&mut self, manifest: UpdateManifest) {
        if self.headless_mode
            || self.manager_update_apply_rx.is_some()
            || self.worker_rx.is_some()
            || self.open_rx.is_some()
        {
            return;
        }
        let exe_dir = match std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        {
            Some(d) => d,
            None => {
                self.state.manager_update_error = Some(
                    "Could not determine rsm-manager.exe folder. Please update from the Download page."
                        .to_string(),
                );
                return;
            }
        };
        let (_, allow_loopback) = resolve_manifest_url();
        let (tx, rx) = mpsc::channel();
        self.manager_update_apply_rx = Some(rx);
        self.state.manager_update_applying = true;
        self.state.manager_update_error = None;
        self.state.manager_update_status = Some(format!(
            "Downloading and verifying RSM Stage Manager v{}...",
            manifest.version
        ));
        thread::spawn(move || {
            let res = download_and_stage_update(&manifest, &exe_dir, allow_loopback);
            let _ = tx.send(res);
        });
    }

    fn poll_manager_updater(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.manager_update_check_rx {
            match rx.try_recv() {
                Ok((manual, outcome)) => {
                    self.manager_update_check_rx = None;
                    self.state.manager_update_checking = false;
                    match outcome {
                        UpdateCheckOutcome::UpdateAvailable(manifest) => {
                            self.state.manager_update_status = Some(format!(
                                "Update available: v{}",
                                manifest.version
                            ));
                            self.state.manager_update_error = None;
                            self.state.manager_update_available = Some(manifest);
                            if manual {
                                self.state.manager_update_dismissed = false;
                            }
                        }
                        UpdateCheckOutcome::UpToDate { current, .. } => {
                            self.state.manager_update_available = None;
                            if manual {
                                let msg = format!("RSM Stage Manager is up to date (v{current}).");
                                self.state.manager_update_status = Some(msg.clone());
                                self.state.status_note = Some(msg);
                            }
                        }
                        UpdateCheckOutcome::Failed(reason) => {
                            // Automatic startup check is strictly silent on offline/network error.
                            if manual {
                                self.state.manager_update_status = Some(format!("Update check failed: {reason}"));
                                self.state.status_note = Some(format!(
                                    "Could not check for updates: {reason}"
                                ));
                            }
                        }
                    }
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(120));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.manager_update_check_rx = None;
                    self.state.manager_update_checking = false;
                }
            }
        }

        if let Some(rx) = &self.manager_update_apply_rx {
            match rx.try_recv() {
                Ok(result) => {
                    self.manager_update_apply_rx = None;
                    match result {
                        Ok(staged) => {
                            // Re-check that no stage install/open worker started while downloading.
                            if self.worker_rx.is_some() || self.open_rx.is_some() {
                                let _ = std::fs::remove_dir_all(&staged.staging_dir);
                                self.state.manager_update_applying = false;
                                self.state.manager_update_error = Some(
                                    "A stage operation is in progress. Wait for it to finish, then click RETRY UPDATE."
                                        .to_string(),
                                );
                            } else {
                                match launch_update_swap_helper(&staged) {
                                    Ok(_) => {
                                        self.state.manager_update_status = Some(format!(
                                            "Restarting into RSM Stage Manager v{}...",
                                            staged.version
                                        ));
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                    Err(e) => {
                                        let _ = std::fs::remove_dir_all(&staged.staging_dir);
                                        self.state.manager_update_applying = false;
                                        self.state.manager_update_error = Some(e);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            self.state.manager_update_applying = false;
                            self.state.manager_update_error = Some(e);
                        }
                    }
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.manager_update_apply_rx = None;
                    self.state.manager_update_applying = false;
                }
            }
        }
    }

    fn enqueue_startup_packs(&mut self, cli_packs: Vec<PathBuf>, beside_packs: Vec<PathBuf>) {
        let ready = matches!(self.state.screen, ScreenState::StageList)
            && self.state.game_root.is_some()
            && !self.state.game_running
            && self.state.mod_conflict.is_none()
            && self.state.unsupported_game.is_none();
        if !ready {
            return;
        }

        for p in cli_packs {
            self.pending_pack_queue.push_back(p);
        }

        let installed_build_ids: std::collections::BTreeSet<String> = self
            .stage_manager()
            .and_then(|m| m.list_installed().ok())
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.manifest.build_id)
            .collect();

        for p in beside_packs {
            let already_same_build = read_manifest_from_rsmstage(&p)
                .map(|m| installed_build_ids.contains(&m.build_id))
                .unwrap_or(false);
            if !already_same_build {
                self.pending_pack_queue.push_back(p);
            }
        }

        self.open_next_queued_pack();
    }

    fn open_next_queued_pack(&mut self) {
        if let Some(next_pack) = self.pending_pack_queue.pop_front() {
            self.open_pack_preview(next_pack);
        }
    }

    /// Construct a headless snapshot instance for deterministic off-screen PNG rendering.
    pub fn new_headless(state: AppViewState) -> Self {
        Self {
            state,
            settings: AppSettings::default(),
            last_confirm_button_rect: None,
            last_main_scroll_offset_y: 0.0,
            qr_texture: None,
            app_icon_texture: None,
            contact_sheet_textures: BTreeMap::new(),
            contact_sheet_modal: None,
            fonts_installed: false,
            headless_mode: true,
            pending_pack_queue: VecDeque::new(),
            worker_rx: None,
            catalog_refresh_rx: None,
            open_rx: None,
            open_cancel: None,
            open_path: None,
            open_started: None,
            verify_cache: None,
            last_open_from_cache: false,
            manager_update_check_rx: None,
            manager_update_apply_rx: None,
        }
    }

    fn get_or_load_contact_sheet_texture(
        &mut self,
        ctx: &egui::Context,
        key: &str,
        bytes: &[u8],
    ) -> Option<TextureHandle> {
        if let Some(existing) = self.contact_sheet_textures.get(key) {
            return Some(existing.clone());
        }
        let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(64 * 1024 * 1024); // 64 MiB cap before decode
        reader.limits(limits);
        let (w, h) = reader.into_dimensions().ok()?;
        if w == 0 || h == 0 || w > 4096 || h > 4096 {
            return None;
        }
        let mut reader2 = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?;
        let mut limits2 = image::Limits::default();
        limits2.max_image_width = Some(4096);
        limits2.max_image_height = Some(4096);
        limits2.max_alloc = Some(64 * 1024 * 1024);
        reader2.limits(limits2);
        let img = reader2.decode().ok()?;
        let rgba = img.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let color_image = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
        let handle = ctx.load_texture(
            format!("rsm_contact_sheet_{key}"),
            color_image,
            TextureOptions::LINEAR,
        );
        self.contact_sheet_textures
            .insert(key.to_string(), handle.clone());
        Some(handle)
    }

    fn ensure_initialized(&mut self, ctx: &egui::Context) {
        if !self.fonts_installed {
            install_fonts_and_style(ctx);
            self.fonts_installed = true;
        }
        if self.qr_texture.is_none() {
            if let Ok(img) = image::load_from_memory(kofi_qr_png_bytes()) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                // Strictly NEAREST sampling so integer-scaled QR modules stay razor sharp.
                let handle = ctx.load_texture("rsm_kofi_qr", color_image, TextureOptions::NEAREST);
                self.qr_texture = Some(handle);
            }
        }
        if self.app_icon_texture.is_none() {
            if let Ok(img) = image::load_from_memory(APP_ICON_PNG) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let handle =
                    ctx.load_texture("rsm_manager_app_icon", color_image, TextureOptions::LINEAR);
                self.app_icon_texture = Some(handle);
            }
        }
    }

    fn stage_manager(&self) -> Option<StageManager> {
        let root = self.state.game_root.as_ref()?;
        let paks_dir = root.join("acr").join("Content").join("Paks");
        let mods_dir = paks_dir.join("~mods");
        Some(StageManager::new(paks_dir, mods_dir, app_data_dir()))
    }

    pub fn refresh_from_disk(&mut self) {
        if matches!(self.state.screen, ScreenState::SelfCheckFailed { .. }) {
            return;
        }

        self.state.game_running = find_running_acr_process().ok().flatten().is_some();

        let detected = detect_acr_install();
        let game_root = self
            .settings
            .game_root
            .clone()
            .filter(|p| p.join("acr").join("Content").join("Paks").exists())
            .or_else(|| detected.as_ref().map(|d| d.game_root.clone()));

        let Some(root) = game_root else {
            self.state.game_root = None;
            self.state.mods_dir = None;
            self.state.game_build_id = None;
            self.state.screen = ScreenState::GameNotFound {
                last_checked: r"Windows Registry & Steam libraryfolders.vdf".to_string(),
            };
            return;
        };

        let paks_dir = root.join("acr").join("Content").join("Paks");
        let mods_dir = paks_dir.join("~mods");
        self.state.game_root = Some(root.clone());
        self.state.mods_dir = Some(mods_dir.clone());
        self.state.game_build_id = detected
            .as_ref()
            .filter(|d| d.game_root == root)
            .map(|d| d.build_id.clone());
        self.state.drive_free_bytes = available_disk_space(&mods_dir).unwrap_or(0);
        if let Some(prefix) = root.to_str().and_then(|s| s.get(0..3)) {
            self.state.drive_label = prefix.to_string();
        }

        if self.settings.game_root.as_ref() != Some(&root) {
            self.settings.game_root = Some(root);
            let _ = save_settings(&self.settings);
        }

        let Some(mgr) = self.stage_manager() else {
            return;
        };

        if mgr.journal_path().exists() {
            if let Ok(bytes) = std::fs::read(mgr.journal_path()) {
                if let Ok(rec) = serde_json::from_slice::<rsm_core::journal::JournalRecord>(&bytes)
                {
                    self.state.screen = ScreenState::JournalRecovery(JournalRecoveryView {
                        stage_id: rec.stage_id,
                        operation: format!("{:?}", rec.operation),
                        interrupted_step: format!("{:?}", rec.state),
                        detail: "A previous operation was interrupted before completion. Roll back to restore a clean ~mods folder."
                            .to_string(),
                    });
                    return;
                }
            }
        }

        let mut stages = Vec::new();
        let mut installed_builds = Vec::new();
        if let Ok(records) = mgr.list_installed() {
            for rec in records {
                let total_bytes: u64 = rec
                    .mod_files
                    .iter()
                    .filter_map(|f| std::fs::metadata(mods_dir.join(f)).ok())
                    .map(|m| m.len())
                    .sum();
                let surface = surface_label_from_card(&rec.menu_card);
                let length_km = rec.menu_card.variants.first().map(|v| v.length_km);
                installed_builds.push((
                    rec.manifest.stage_id.clone(),
                    rec.manifest.build_number.to_string(),
                ));
                let (approved_by, approved_date) = if let Some(app) = &rec.menu_art_approval {
                    (
                        Some(app.approved_by.clone()),
                        Some(app.approved_date_short().to_string()),
                    )
                } else if rec.menu_card.menu_art_approved == Some(true) {
                    let date_short = rec.menu_card.menu_art_approved_at_utc.as_deref().map(|s| {
                        let t = s.trim();
                        if t.len() >= 10 && t.as_bytes()[4] == b'-' && t.as_bytes()[7] == b'-' {
                            t[..10].to_string()
                        } else {
                            t.to_string()
                        }
                    });
                    (rec.menu_card.menu_art_approved_by.clone(), date_short)
                } else {
                    (None, None)
                };
                let channel = if rec.channel == StageChannel::Draft
                    || rec.menu_card.channel == StageChannel::Draft
                {
                    StageChannel::Draft
                } else {
                    StageChannel::Release
                };
                let sheet_cache = mgr.contact_sheet_cache_path(&rec.manifest.stage_id);
                let contact_sheet_jpeg = std::fs::read(&sheet_cache).ok();
                let terrain_accuracy = rec
                    .manifest
                    .terrain_accuracy
                    .clone()
                    .or_else(|| rec.menu_card.terrain_accuracy.clone());
                stages.push(StageRowView {
                    stage_id: rec.manifest.stage_id.clone(),
                    rally_id: rec.manifest.rally_id.clone(),
                    rally_name: rec.manifest.rally_name.clone(),
                    stage_name: rec.manifest.stage_name.clone(),
                    maker_name: rec.manifest.maker_name.clone(),
                    maker_url: rec.manifest.maker_url.clone(),
                    display_label: rec.manifest.display_label.clone(),
                    build_number: rec.manifest.build_number.to_string(),
                    full_build_id: rec.manifest.build_id.clone(),
                    short_build_id: rec.manifest.short_build_id().to_string(),
                    stage_order: rec.manifest.stage_order.or(rec.menu_card.stage_order),
                    pack_kind: rec.manifest.effective_pack_kind(),
                    size_bytes: total_bytes,
                    is_legacy: false,
                    update_available_build: None,
                    update_page_url: None,
                    summary: rec.manifest.summary.clone(),
                    surface,
                    length_km,
                    signature_status: rec.signature_status,
                    channel,
                    menu_art_approved_by: approved_by,
                    menu_art_approved_date: approved_date,
                    contact_sheet_jpeg,
                    terrain_accuracy,
                });
            }
        }

        // Offline-safe update check merging local versions_url + cached versions.json + verified TrustCatalog
        let trust_dir = app_data_dir().join("trust");
        let trust_catalog = rsm_core::trust_catalog::load_cached_trust_catalog(&trust_dir);
        let cached_versions = cached_versions_path();
        let updates_map = check_all_updates(
            self.settings.versions_url.as_deref(),
            Some(&cached_versions),
            trust_catalog.as_ref(),
            &installed_builds,
        );
        for st in &mut stages {
            if let Some(hint) = updates_map.get(&st.stage_id) {
                st.update_available_build = Some(hint.display_text.clone());
                st.update_page_url = hint.page_url.clone();
            }
        }

        self.state.mod_conflict = None;
        self.state.acr_daily_notice = None;
        self.state.foreign_stages.clear();
        if let Ok(scan) = scan_mods_dir(&mods_dir) {
            self.state.acr_daily_notice = scan.acr_daily_notice();

            for fp in &scan.foreign_stage_packs {
                let included = !fp.is_parked
                    && self
                        .settings
                        .included_foreign_stems
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&fp.stem));
                self.state.foreign_stages.push(ForeignStageView {
                    stem: fp.stem.clone(),
                    display_name: fp.display_name.clone(),
                    has_menu_tables: fp.has_menu_tables,
                    is_parked: fp.is_parked,
                    requires_priority_3: fp.requires_priority_3,
                    included_in_merge: included,
                    file_count: fp.files.len(),
                    reason: fp.reason.clone(),
                });
            }

            // Only show blocking red conflict banner for active conflicting registries NOT opted into co-merge
            let conflicts: Vec<String> = scan
                .foreign_mods
                .iter()
                .filter(|m| {
                    if !m.is_conflicting_registry {
                        return false;
                    }
                    let stem = Path::new(&m.file_name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&m.file_name);
                    !self
                        .settings
                        .included_foreign_stems
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(stem))
                })
                .map(|m| m.file_name.clone())
                .collect();
            if !conflicts.is_empty() {
                self.state.mod_conflict = Some(ModConflictBanner {
                    conflicting_files: conflicts,
                    mods_dir: mods_dir.clone(),
                });
            }

            if !scan.legacy_es5_files.is_empty() {
                let legacy_bytes: u64 = scan
                    .legacy_es5_files
                    .iter()
                    .filter_map(|p| std::fs::metadata(p).ok())
                    .map(|m| m.len())
                    .sum();
                stages.push(StageRowView {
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
                    size_bytes: legacy_bytes,
                    is_legacy: true,
                    update_available_build: None,
                    update_page_url: None,
                    summary: Some(
                        "Legacy single-stage ES5 files detected in ~mods. Back them up safely or install an updated ES5 pack to migrate."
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
                });
            }
        }

        self.state.stages = stages;
        if !matches!(self.state.screen, ScreenState::CatalogBrowser) {
            self.state.screen = ScreenState::StageList;
        }
    }

    fn apply_update_hints_to_stages(&mut self) {
        let installed_builds: Vec<(String, String)> = self
            .state
            .stages
            .iter()
            .filter(|s| !s.is_legacy)
            .map(|s| (s.stage_id.clone(), s.build_number.clone()))
            .collect();
        if installed_builds.is_empty() {
            return;
        }
        let trust_dir = app_data_dir().join("trust");
        let trust_catalog = rsm_core::trust_catalog::load_cached_trust_catalog(&trust_dir);
        let cached_versions = cached_versions_path();
        let updates_map = check_all_updates(
            self.settings.versions_url.as_deref(),
            Some(&cached_versions),
            trust_catalog.as_ref(),
            &installed_builds,
        );
        for st in &mut self.state.stages {
            if st.is_legacy {
                continue;
            }
            if let Some(hint) = updates_map.get(&st.stage_id) {
                st.update_available_build = Some(hint.display_text.clone());
                st.update_page_url = hint.page_url.clone();
            } else {
                st.update_available_build = None;
                st.update_page_url = None;
            }
        }
    }

    fn open_legacy_conflict_screen(
        &mut self,
        pending_pack: Option<PathBuf>,
        pending_stage_name: Option<String>,
    ) {
        let Some(mods_dir) = self.state.mods_dir.clone() else {
            return;
        };
        let legacy_files: Vec<String> = scan_mods_dir(&mods_dir)
            .map(|s| {
                s.legacy_es5_files
                    .into_iter()
                    .filter_map(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();

        self.state.screen = ScreenState::LegacyConflict(LegacyConflictView {
            legacy_files,
            mods_dir,
            pending_pack,
            pending_stage_name,
        });
    }

    /// Open a dropped / picked pack. Returns at once: the screen switches to `OpeningPack`
    /// (file name + size) in the same frame; a worker thread reads the card (~1 ms) and runs
    /// the full check with progress. Nothing heavy runs on the UI thread.
    fn open_pack_preview(&mut self, pack_path: PathBuf) {
        if self.stage_manager().is_none() {
            return;
        }
        self.cancel_opening(false);
        let file_name = pack_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pack.rsmstage")
            .to_string();
        let file_size = std::fs::metadata(&pack_path).map(|m| m.len()).unwrap_or(0);
        self.state.success_banner = None;
        self.state.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name,
            file_size,
            phase: OpeningPhase::Reading,
            peek: None,
            bytes_done: 0,
            bytes_total: file_size,
            bytes_per_sec: 0.0,
            queue_remaining: self.pending_pack_queue.len(),
        });

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.open_rx = Some(rx);
        self.open_cancel = Some(cancel.clone());
        self.open_path = Some(pack_path.clone());
        self.open_started = Some(Instant::now());
        self.last_open_from_cache = false;
        let cache = self.verify_cache.clone();
        let headless = self.headless_mode;
        let job = move || run_open_worker(&pack_path, cache.as_ref(), &cancel, &tx);
        if headless {
            // Headless tests: run inline so results are deterministic.
            job();
        } else {
            thread::spawn(job);
        }
    }

    /// Stop the running "open a pack" worker (if any). `to_list` = go back to the stage list.
    fn cancel_opening(&mut self, to_list: bool) {
        if let Some(c) = self.open_cancel.take() {
            c.store(true, AtomicOrdering::Relaxed);
        }
        let was_open = self.open_rx.take().is_some();
        self.open_path = None;
        self.open_started = None;
        if to_list && was_open {
            self.pending_pack_queue.clear();
            self.state.screen = ScreenState::StageList;
            self.state.status_note = Some(
                "Check stopped. Nothing was written to your game folder.".to_string(),
            );
        }
    }

    fn peek_summary(&self, peek: &PackPeek, card_image: Option<Arc<ColorImage>>) -> PeekSummary {
        let m = &peek.manifest;
        let existing = self
            .state
            .stages
            .iter()
            .find(|s| s.stage_id == m.stage_id && !s.is_legacy);
        let (version_change, installed_version) = match existing {
            Some(ex) => {
                let kind = match ex.build_number.parse::<BuildNumber>() {
                    Ok(old_bn) => match m.build_number.cmp(&old_bn) {
                        Ordering::Greater => VersionChangeKind::Upgrade,
                        Ordering::Less => VersionChangeKind::Downgrade,
                        Ordering::Equal => VersionChangeKind::ReinstallSame,
                    },
                    Err(_) => VersionChangeKind::Upgrade,
                };
                (
                    kind,
                    Some(format_short_version(ex.display_label.as_deref(), &ex.build_number)),
                )
            }
            None => (VersionChangeKind::NewInstall, None),
        };
        PeekSummary {
            stage_name: m.stage_name.clone(),
            rally_name: m.rally_name.clone(),
            maker_name: m.maker_name.clone(),
            incoming_version: format_full_version(
                m.display_label.as_deref(),
                &m.build_number.to_string(),
            ),
            surface: peek.menu_card.as_ref().and_then(surface_label_from_card),
            length_km: peek
                .menu_card
                .as_ref()
                .and_then(|c| c.variants.first().map(|v| v.length_km)),
            version_change,
            installed_version,
            card_image,
        }
    }

    fn poll_opening(&mut self, ctx: &egui::Context) {
        if self.open_rx.is_some() && !matches!(self.state.screen, ScreenState::OpeningPack(_)) {
            // The user went to another screen: stop the check quietly.
            self.cancel_opening(false);
            return;
        }
        let Some(rx) = &self.open_rx else {
            return;
        };
        let mut events = Vec::new();
        loop {
            match rx.try_recv() {
                Ok(ev) => events.push(ev),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => break,
            }
        }
        ctx.request_repaint();
        for ev in events {
            match ev {
                OpenEvent::Peek(peek, img) => {
                    let summary = self.peek_summary(&peek, img);
                    if let ScreenState::OpeningPack(v) = &mut self.state.screen {
                        v.peek = Some(summary);
                        if v.phase == OpeningPhase::Reading {
                            v.phase = OpeningPhase::Checking;
                        }
                    }
                }
                OpenEvent::PeekFailed(e) => {
                    // The full check would fail the same way: say so now, plainly.
                    let fname = self.opening_file_name();
                    self.cancel_opening(false);
                    self.pending_pack_queue.clear();
                    self.state.screen = ScreenState::BrokenPack(BrokenPackView {
                        file_name: fname,
                        technical_reason: e.to_string(),
                        is_signature_tampered: false,
                    });
                    return;
                }
                OpenEvent::Progress { done, total } => {
                    let elapsed = self
                        .open_started
                        .map(|t| t.elapsed().as_secs_f64())
                        .unwrap_or(0.0);
                    if let ScreenState::OpeningPack(v) = &mut self.state.screen {
                        v.bytes_done = done;
                        v.bytes_total = total;
                        if elapsed > 0.25 && done > 0 {
                            let inst = done as f64 / elapsed;
                            v.bytes_per_sec = if v.bytes_per_sec > 0.0 {
                                v.bytes_per_sec * 0.8 + inst * 0.2
                            } else {
                                inst
                            };
                        }
                        if v.phase == OpeningPhase::Reading {
                            v.phase = OpeningPhase::Checking;
                        }
                    }
                }
                OpenEvent::Checked { result, from_cache } => {
                    let path = self.open_path.clone();
                    let fname = self.opening_file_name();
                    self.open_rx = None;
                    self.open_cancel = None;
                    self.open_path = None;
                    self.open_started = None;
                    match (result, path) {
                        (Ok(inspected), Some(path)) => {
                            self.finish_pack_preview(path, inspected, from_cache);
                        }
                        (Err(rsm_core::RsmError::Cancelled), _) => {
                            self.state.screen = ScreenState::StageList;
                        }
                        (Err(e), _) => {
                            let is_sig_tampered = matches!(
                                e,
                                rsm_core::RsmError::SignatureTampered(_)
                                    | rsm_core::RsmError::PackRevoked(_)
                            );
                            self.pending_pack_queue.clear();
                            self.state.screen = ScreenState::BrokenPack(BrokenPackView {
                                file_name: fname,
                                technical_reason: e.to_string(),
                                is_signature_tampered: is_sig_tampered,
                            });
                        }
                        (Ok(_), None) => {}
                    }
                    return;
                }
            }
        }
    }

    fn opening_file_name(&self) -> String {
        match &self.state.screen {
            ScreenState::OpeningPack(v) => v.file_name.clone(),
            _ => self
                .open_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("pack.rsmstage")
                .to_string(),
        }
    }

    /// Second half of opening a pack, on the UI thread, after the full check passed:
    /// build the Action Preview from the check result (no file re-read; ~2 ms).
    fn finish_pack_preview(&mut self, pack_path: PathBuf, inspected: InspectedPack, from_cache: bool) {
        self.last_open_from_cache = from_cache;
        let Some(mgr) = self.stage_manager() else {
            return;
        };
        let preview = match mgr.preview_install_from_inspected(&inspected) {
            Ok(p) => p,
            Err(e) => {
                let is_sig_tampered = matches!(
                    e,
                    rsm_core::RsmError::SignatureTampered(_) | rsm_core::RsmError::PackRevoked(_)
                );
                let fname = pack_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("pack.rsmstage")
                    .to_string();
                self.state.screen = ScreenState::BrokenPack(BrokenPackView {
                    file_name: fname,
                    technical_reason: e.to_string(),
                    is_signature_tampered: is_sig_tampered,
                });
                return;
            }
        };
        let validated = inspected.validated;

        let m = &validated.manifest;

        // If legacy zz_aveyron_* files exist and this pack does NOT auto-migrate them,
        // show the calm "Legacy Mod Detected in ~mods" screen with 1-click backup instead of an error!
        if !preview.is_legacy_migration {
            if let Ok(scan) = scan_mods_dir(&mgr.mods_dir) {
                if !scan.legacy_es5_files.is_empty() {
                    let stage_desc = format!("{} ({})", m.stage_name, m.rally_name);
                    self.open_legacy_conflict_screen(Some(pack_path), Some(stage_desc));
                    return;
                }
            }
        }

        let card_opt = read_menu_card_from_rsmstage(&pack_path).ok().flatten();
        let surface = card_opt.as_ref().and_then(surface_label_from_card);
        let length_km = card_opt
            .as_ref()
            .and_then(|c| c.variants.first().map(|v| v.length_km));

        let existing_stage = self
            .state
            .stages
            .iter()
            .find(|s| s.stage_id == m.stage_id && !s.is_legacy);

        let format_short_ver = |label: Option<&str>, bn: &str| -> String {
            let short_b = bn.split('-').next().unwrap_or(bn);
            match label.map(str::trim).filter(|s| !s.is_empty()) {
                Some(l) if l.starts_with('v') || l.starts_with('V') => format!("{l} ({short_b})"),
                Some(l) => format!("v{l} ({short_b})"),
                None => bn.to_string(),
            }
        };

        let format_full_ver = |label: Option<&str>, bn: &str| -> String {
            match label.map(str::trim).filter(|s| !s.is_empty()) {
                Some(l) if l.starts_with('v') || l.starts_with('V') => {
                    format!("{l} \u{00b7} {bn}")
                }
                Some(l) => format!("v{l} \u{00b7} {bn}"),
                None => bn.to_string(),
            }
        };

        let new_version_short =
            format_short_ver(m.display_label.as_deref(), &m.build_number.to_string());
        let (version_change, old_version_short, current_version) =
            if let Some(ex) = existing_stage {
                let old_short = format_short_ver(ex.display_label.as_deref(), &ex.build_number);
                let cur_full = format_full_ver(ex.display_label.as_deref(), &ex.build_number);
                let kind = match ex.build_number.parse::<BuildNumber>() {
                    Ok(old_bn) => match m.build_number.cmp(&old_bn) {
                        Ordering::Greater => VersionChangeKind::Upgrade,
                        Ordering::Less => VersionChangeKind::Downgrade,
                        Ordering::Equal => VersionChangeKind::ReinstallSame,
                    },
                    Err(_) => VersionChangeKind::Upgrade,
                };
                (kind, Some(old_short), Some(cur_full))
            } else {
                (VersionChangeKind::NewInstall, None, None)
            };

        let effective_sig = preview.signature_status.clone();
        let is_verified = effective_sig.is_verified();
        let overwriting_verified_stage = existing_stage
            .is_some_and(|ex| ex.signature_status.is_verified())
            && !is_verified;

        let (headline, confirm_label) = if preview.is_legacy_migration {
            (
                "MIGRATE & INSTALL STAGE".to_string(),
                if is_verified {
                    "MIGRATE & INSTALL".to_string()
                } else {
                    "INSTALL UNVERIFIED STAGE".to_string()
                },
            )
        } else if version_change == VersionChangeKind::Downgrade {
            (
                "DOWNGRADE STAGE".to_string(),
                if is_verified {
                    "DOWNGRADE STAGE".to_string()
                } else {
                    "INSTALL UNVERIFIED STAGE".to_string()
                },
            )
        } else if version_change == VersionChangeKind::ReinstallSame {
            (
                "REINSTALL STAGE".to_string(),
                if is_verified {
                    "REINSTALL STAGE".to_string()
                } else {
                    "INSTALL UNVERIFIED STAGE".to_string()
                },
            )
        } else if preview.operation == OperationKind::Update {
            (
                "UPDATE STAGE".to_string(),
                if is_verified {
                    "UPDATE STAGE".to_string()
                } else {
                    "INSTALL UNVERIFIED STAGE".to_string()
                },
            )
        } else {
            (
                "INSTALL STAGE".to_string(),
                if is_verified {
                    "INSTALL STAGE".to_string()
                } else {
                    "INSTALL UNVERIFIED STAGE".to_string()
                },
            )
        };

        let mut files = Vec::new();
        for p in &preview.files_to_delete {
            let sz = std::fs::metadata(p).map(|md| md.len()).unwrap_or(0);
            files.push(PreviewFileRow {
                action: "DELETE".to_string(),
                path: format!(
                    "~mods\\{}",
                    p.file_name().and_then(|n| n.to_str()).unwrap_or_default()
                ),
                size_bytes: sz,
            });
        }
        for p in &preview.files_to_add {
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let sz = m
                .files
                .iter()
                .find(|f| Path::new(&f.path).file_name().and_then(|n| n.to_str()) == Some(fname))
                .map(|f| f.size)
                .unwrap_or(0);
            files.push(PreviewFileRow {
                action: "ADD".to_string(),
                path: format!("~mods\\{fname}"),
                size_bytes: sz,
            });
        }
        for p in &preview.files_to_replace {
            let fname = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let sz = m
                .files
                .iter()
                .find(|f| Path::new(&f.path).file_name().and_then(|n| n.to_str()) == Some(fname))
                .map(|f| f.size)
                .unwrap_or(0);
            files.push(PreviewFileRow {
                action: "REPLACE".to_string(),
                path: format!("~mods\\{fname}"),
                size_bytes: sz,
            });
        }

        let incoming_version =
            format_full_ver(m.display_label.as_deref(), &m.build_number.to_string());

        let (menu_art_approved_by, menu_art_approved_date) =
            if let Some(app) = &validated.menu_art_approval {
                (
                    Some(app.approved_by.clone()),
                    Some(app.approved_date_short().to_string()),
                )
            } else {
                (None, None)
            };
        let contact_sheet_jpeg = if validated.has_contact_sheet {
            read_contact_sheet_from_rsmstage(&pack_path).ok().flatten()
        } else {
            None
        };

        self.state.screen = ScreenState::ActionPreview(ActionPreviewView {
            operation: preview.operation,
            headline,
            confirm_label,
            stage_name: m.stage_name.clone(),
            rally_name: m.rally_name.clone(),
            maker_name: m.maker_name.clone(),
            maker_url: m.maker_url.clone(),
            current_version,
            incoming_version,
            short_build_id: m.short_build_id().to_string(),
            version_change,
            old_version_short,
            new_version_short,
            signature_status: effective_sig,
            utoc_files_checked: validated.utoc_files_checked,
            is_legacy_migration: preview.is_legacy_migration,
            files,
            required_bytes: preview.required_bytes,
            available_bytes: preview.available_bytes,
            drive_label: self.state.drive_label.clone(),
            source_pack: Some(pack_path),
            target_stage_id: m.stage_id.clone(),
            queue_remaining: self.pending_pack_queue.len(),
            surface,
            length_km,
            channel: validated.channel,
            menu_art_approved_by,
            menu_art_approved_date,
            contact_sheet_jpeg,
            unverified_risk_acknowledged: false,
            overwriting_verified_stage,
            pack_kind: preview.pack_kind,
            recipe_tools_guidance: preview.recipe_tools_guidance,
            terrain_accuracy: preview.terrain_accuracy,
        });
    }

    fn open_remove_preview(&mut self, stage_id: &str) {
        let Some(mgr) = self.stage_manager() else {
            return;
        };
        let Some(stage) = self
            .state
            .stages
            .iter()
            .find(|s| s.stage_id == stage_id && !s.is_legacy)
            .cloned()
        else {
            return;
        };
        let Ok(prev) = mgr.preview_remove(stage_id) else {
            return;
        };

        let mut files = Vec::new();
        for p in &prev.files_to_delete {
            let sz = std::fs::metadata(p).map(|md| md.len()).unwrap_or(0);
            files.push(PreviewFileRow {
                action: "DELETE".to_string(),
                path: format!(
                    "~mods\\{}",
                    p.file_name().and_then(|n| n.to_str()).unwrap_or_default()
                ),
                size_bytes: sz,
            });
        }
        for p in &prev.files_to_replace {
            files.push(PreviewFileRow {
                action: "REBUILD".to_string(),
                path: format!(
                    "~mods\\{}",
                    p.file_name().and_then(|n| n.to_str()).unwrap_or_default()
                ),
                size_bytes: 0,
            });
        }

        self.state.screen = ScreenState::ActionPreview(ActionPreviewView {
            operation: OperationKind::Remove,
            headline: "REMOVE STAGE".to_string(),
            confirm_label: "REMOVE STAGE".to_string(),
            stage_name: stage.stage_name,
            rally_name: stage.rally_name,
            maker_name: stage.maker_name,
            maker_url: stage.maker_url,
            current_version: Some(stage.build_number.clone()),
            incoming_version: stage.build_number.clone(),
            short_build_id: stage.short_build_id,
            version_change: VersionChangeKind::Remove,
            old_version_short: None,
            new_version_short: stage.build_number,
            signature_status: stage.signature_status,
            utoc_files_checked: 0,
            is_legacy_migration: false,
            files,
            required_bytes: prev.required_bytes,
            available_bytes: prev.available_bytes,
            drive_label: self.state.drive_label.clone(),
            source_pack: None,
            target_stage_id: stage_id.to_string(),
            queue_remaining: 0,
            surface: stage.surface,
            length_km: stage.length_km,
            channel: stage.channel,
            menu_art_approved_by: stage.menu_art_approved_by,
            menu_art_approved_date: stage.menu_art_approved_date,
            contact_sheet_jpeg: stage.contact_sheet_jpeg,
            unverified_risk_acknowledged: true,
            overwriting_verified_stage: false,
            pack_kind: stage.pack_kind,
            recipe_tools_guidance: None,
            terrain_accuracy: stage.terrain_accuracy,
        });
    }

    fn execute_preview(&mut self, preview: ActionPreviewView) {
        let Some(root) = self.state.game_root.clone() else {
            return;
        };
        let paks_dir = root.join("acr").join("Content").join("Paks");
        let mods_dir = paks_dir.join("~mods");
        let state_dir = app_data_dir();
        let included_foreign = self.settings.included_foreign_stems.clone();
        let acr_daily_active = self.state.acr_daily_notice.is_some();

        // If installing while un-included active foreign registries exist, prompt cleanly!
        if matches!(
            preview.operation,
            OperationKind::Install | OperationKind::Update
        ) {
            let unincluded_active: Vec<String> = self
                .state
                .foreign_stages
                .iter()
                .filter(|f| !f.is_parked && f.has_menu_tables && !f.included_in_merge)
                .map(|f| f.stem.clone())
                .collect();
            if !unincluded_active.is_empty() {
                self.state.rebuild_prompt = Some(RebuildPromptView {
                    active_foreign_stems: unincluded_active,
                    pending_pack: preview.source_pack.clone(),
                });
                self.state.screen = ScreenState::StageList;
                return;
            }
        }

        let (tx, rx) = mpsc::channel();
        self.worker_rx = Some(rx);

        match preview.operation {
            OperationKind::Install | OperationKind::Update => {
                let Some(pack_path) = preview.source_pack else {
                    self.worker_rx = None;
                    return;
                };
                let title = format!("INSTALLING {}", preview.stage_name.to_ascii_uppercase());
                let step_labels = [
                    "1. Validating & sandboxing .utoc\u{2026}".to_string(),
                    "2. Copying verified stage pack to ~mods\u{2026}".to_string(),
                    "3. Rebuilding 11-table registry\u{2026}".to_string(),
                ];
                self.state.screen = ScreenState::WorkingProgress(ProgressView {
                    title: title.clone(),
                    step_index: 0,
                    step_labels: step_labels.clone(),
                    fraction: 0.15,
                    detail_mono: "Checking SHA-256, Layer 1 .utoc sandbox & Ed25519 signature\u{2026}"
                        .to_string(),
                    can_cancel: false,
                });

                thread::spawn(move || {
                    let mgr = StageManager::new(paks_dir, mods_dir, state_dir);
                    let _ = tx.send(WorkerEvent::Progress(ProgressView {
                        title: title.clone(),
                        step_index: 1,
                        step_labels: step_labels.clone(),
                        fraction: 0.55,
                        detail_mono: "Extracting verified stage pack & rebuilding 11 DataTables\u{2026}"
                            .to_string(),
                        can_cancel: false,
                    }));

                    match mgr.install_stage_with_foreign(&pack_path, &included_foreign) {
                        Ok(report) => {
                            let ver_str = match &report.manifest.display_label {
                                Some(lbl) if !lbl.trim().is_empty() => {
                                    let v = if lbl.starts_with('v') || lbl.starts_with('V') {
                                        lbl.clone()
                                    } else {
                                        format!("v{lbl}")
                                    };
                                    format!("{v} \u{00b7} {}", report.manifest.build_number)
                                }
                                _ => report.manifest.build_number.to_string(),
                            };
                            let daily_note = if acr_daily_active {
                                " Refresh ACR Daily to sync its merged stage list."
                            } else {
                                ""
                            };
                            let banner = SuccessBanner {
                                headline:
                                    "INSTALLED & REGISTERED \u{2014} Safe to launch Assetto Corsa Rally!"
                                        .to_string(),
                                detail: format!(
                                    "{}: {} ({}) \u{2022} 11 DataTables merged into {}.{daily_note}",
                                    report.manifest.rally_name,
                                    report.manifest.stage_name,
                                    ver_str,
                                    report.registry_base_name
                                ),
                            };
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::InstallOk {
                                banner,
                                warnings: report.foreign_warnings,
                                open_next_queued: true,
                            }));
                        }
                        Err(rsm_core::RsmError::LegacyRegistryConflict(_)) => {
                            let desc = format!("{} ({})", preview.stage_name, preview.rally_name);
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::LegacyConflict {
                                pack_path,
                                stage_desc: desc,
                            }));
                        }
                        Err(rsm_core::RsmError::Registry(
                            rsm_registry::RegistryError::UnsupportedGameVersion(_),
                        )) => {
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::UnsupportedGame));
                        }
                        Err(rsm_core::RsmError::RecipeToolsMissing { guidance, .. }) => {
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::RecipeToolsNeeded {
                                stage_name: preview.stage_name.clone(),
                                guidance,
                                tools_dir: mgr.tools_dir(),
                            }));
                        }
                        Err(e) => {
                            let is_sig = matches!(
                                e,
                                rsm_core::RsmError::SignatureTampered(_)
                                    | rsm_core::RsmError::PackRevoked(_)
                            );
                            let fname = pack_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("pack.rsmstage")
                                .to_string();
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::BrokenPack {
                                file_name: fname,
                                reason: e.to_string(),
                                is_signature_tampered: is_sig,
                            }));
                        }
                    }
                });
            }
            OperationKind::Remove => {
                let stage_id = preview.target_stage_id.clone();
                let stage_name = preview.stage_name.clone();
                let title = format!("REMOVING {}", stage_name.to_ascii_uppercase());
                let step_labels = [
                    "1. Checking installed stage records\u{2026}".to_string(),
                    "2. Rebuilding 11-table registry for remaining stages\u{2026}".to_string(),
                    "3. Removing stage pack files from ~mods\u{2026}".to_string(),
                ];
                self.state.screen = ScreenState::WorkingProgress(ProgressView {
                    title: title.clone(),
                    step_index: 1,
                    step_labels: step_labels.clone(),
                    fraction: 0.45,
                    detail_mono: "Updating ~mods atomically\u{2026}".to_string(),
                    can_cancel: false,
                });

                thread::spawn(move || {
                    let mgr = StageManager::new(paks_dir, mods_dir, state_dir);
                    match mgr.remove_stage_with_foreign(&stage_id, &included_foreign) {
                        Ok(_) => {
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::RemoveOk {
                                stage_name,
                            }));
                        }
                        Err(e) => {
                            let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::ErrorNote(
                                format!("Remove failed: {e}"),
                            )));
                        }
                    }
                });
            }
        }
    }

    fn request_rebuild_registry(&mut self) {
        if self.headless_mode || self.state.game_running || self.worker_rx.is_some() {
            return;
        }
        let unincluded_active: Vec<String> = self
            .state
            .foreign_stages
            .iter()
            .filter(|f| !f.is_parked && f.has_menu_tables && !f.included_in_merge)
            .map(|f| f.stem.clone())
            .collect();
        if !unincluded_active.is_empty() {
            self.state.rebuild_prompt = Some(RebuildPromptView {
                active_foreign_stems: unincluded_active,
                pending_pack: None,
            });
            return;
        }
        self.start_rebuild_registry_worker();
    }

    fn start_rebuild_registry_worker(&mut self) {
        let Some(root) = self.state.game_root.clone() else {
            return;
        };
        let paks_dir = root.join("acr").join("Content").join("Paks");
        let mods_dir = paks_dir.join("~mods");
        let state_dir = app_data_dir();
        let included_foreign = self.settings.included_foreign_stems.clone();

        let step_labels = [
            "1. Reading installed RSM stage cards\u{2026}".to_string(),
            "2. Merging selected foreign stage DataTables\u{2026}".to_string(),
            "3. Writing & verifying 11-table Zen registry\u{2026}".to_string(),
        ];
        self.state.screen = ScreenState::WorkingProgress(ProgressView {
            title: "REBUILDING 11-TABLE REGISTRY".to_string(),
            step_index: 1,
            step_labels: step_labels.clone(),
            fraction: 0.45,
            detail_mono: "Rebuilding Zen IoStore container atomically\u{2026}".to_string(),
            can_cancel: false,
        });

        let (tx, rx) = mpsc::channel();
        self.worker_rx = Some(rx);
        thread::spawn(move || {
            let mgr = StageManager::new(paks_dir, mods_dir, state_dir);
            match mgr.rebuild_merged_registry(&included_foreign) {
                Ok(rep) => {
                    let foreign_part = if rep.merged_foreign_stems.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " + {} foreign pack(s)",
                            rep.merged_foreign_stems.len()
                        )
                    };
                    let banner = SuccessBanner {
                        headline:
                            "REGISTRY REBUILT \u{2014} Safe to launch Assetto Corsa Rally!"
                                .to_string(),
                        detail: format!(
                            "{} RSM stage(s){} merged into {}.",
                            rep.rsm_stage_count, foreign_part, rep.registry_base_name
                        ),
                    };
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::RebuildOk {
                        banner,
                        warnings: rep.warnings,
                    }));
                }
                Err(e) => {
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::ErrorNote(format!(
                        "Registry rebuild failed: {e}"
                    ))));
                }
            }
        });
    }

    fn start_catalog_download_and_install(&mut self, stage: CatalogStageView) {
        if self.headless_mode || self.state.game_running || self.worker_rx.is_some() {
            return;
        }
        let Some(root) = self.state.game_root.clone() else {
            self.state.status_note = Some(
                "Select your Assetto Corsa Rally folder before downloading stages.".to_string(),
            );
            return;
        };
        let paks_dir = root.join("acr").join("Content").join("Paks");
        let mods_dir = paks_dir.join("~mods");
        let state_dir = app_data_dir();
        let downloads_dir = state_dir.join("downloads");
        let included_foreign = self.settings.included_foreign_stems.clone();
        let acr_daily_active = self.state.acr_daily_notice.is_some();
        let trust_catalog = self.state.catalog.trust_catalog.clone();
        let allow_local = self.state.catalog.allow_local_downloads;

        let title = format!("DOWNLOADING {}", stage.stage_name.to_ascii_uppercase());
        let step_labels = [
            "1. Downloading verified .rsmstage pack\u{2026}".to_string(),
            "2. Verifying SHA-256 & Ed25519 trust\u{2026}".to_string(),
            "3. Installing & rebuilding 11-table registry\u{2026}".to_string(),
        ];
        self.state.screen = ScreenState::WorkingProgress(ProgressView {
            title: title.clone(),
            step_index: 0,
            step_labels: step_labels.clone(),
            fraction: 0.15,
            detail_mono: format!("Fetching {} (zero telemetry)\u{2026}", stage.stage_id),
            can_cancel: false,
        });

        let (tx, rx) = mpsc::channel();
        self.worker_rx = Some(rx);
        thread::spawn(move || {
            let (pack_path, validated, sig_status) = match download_and_verify_catalog_stage(
                &stage,
                trust_catalog.as_ref(),
                &downloads_dir,
                allow_local,
            ) {
                Ok(res) => res,
                Err(e) => {
                    let is_sig = matches!(
                        e,
                        rsm_core::RsmError::SignatureTampered(_)
                            | rsm_core::RsmError::PackRevoked(_)
                            | rsm_core::RsmError::ChecksumMismatch(_, _, _)
                    );
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::BrokenPack {
                        file_name: format!("{}.rsmstage", stage.stage_id),
                        reason: e.to_string(),
                        is_signature_tampered: is_sig,
                    }));
                    return;
                }
            };

            let _ = tx.send(WorkerEvent::Progress(ProgressView {
                title: title.clone(),
                step_index: 1,
                step_labels: step_labels.clone(),
                fraction: 0.55,
                detail_mono: "SHA-256 & Ed25519 trust verified — installing stage\u{2026}"
                    .to_string(),
                can_cancel: false,
            }));

            // If the downloaded pack is not verified by Official/Catalog trust, drop to ActionPreview
            // so the user explicitly acknowledges unverified risk before writing to ~mods.
            if !sig_status.is_verified() {
                let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::CatalogOpenPreview(
                    pack_path,
                )));
                return;
            }

            let _ = tx.send(WorkerEvent::Progress(ProgressView {
                title: title.clone(),
                step_index: 2,
                step_labels: step_labels.clone(),
                fraction: 0.80,
                detail_mono: "Writing verified stage & rebuilding 11 DataTables\u{2026}".to_string(),
                can_cancel: false,
            }));

            let mgr = StageManager::new(paks_dir, mods_dir, state_dir);
            match mgr.install_stage_with_foreign(&pack_path, &included_foreign) {
                Ok(report) => {
                    let daily_note = if acr_daily_active {
                        " Refresh ACR Daily to sync its merged stage list."
                    } else {
                        ""
                    };
                    let kind_note = if validated.pack_kind == PackKind::Recipe {
                        " [CLEAN-ROOM RECIPE]"
                    } else {
                        ""
                    };
                    let banner = SuccessBanner {
                        headline:
                            "INSTALLED & REGISTERED \u{2014} Safe to launch Assetto Corsa Rally!"
                                .to_string(),
                        detail: format!(
                            "{}: {} ({}){} \u{2022} 11 DataTables merged into {}.{daily_note}",
                            report.manifest.rally_name,
                            report.manifest.stage_name,
                            report.manifest.build_number,
                            kind_note,
                            report.registry_base_name
                        ),
                    };
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::InstallOk {
                        banner,
                        warnings: report.foreign_warnings,
                        open_next_queued: false,
                    }));
                }
                Err(rsm_core::RsmError::RecipeToolsMissing { guidance, .. }) => {
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::RecipeToolsNeeded {
                        stage_name: stage.stage_name.clone(),
                        guidance,
                        tools_dir: mgr.tools_dir(),
                    }));
                }
                Err(rsm_core::RsmError::LegacyRegistryConflict(_)) => {
                    let desc = format!("{} ({})", stage.stage_name, stage.rally_name);
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::LegacyConflict {
                        pack_path,
                        stage_desc: desc,
                    }));
                }
                Err(rsm_core::RsmError::Registry(
                    rsm_registry::RegistryError::UnsupportedGameVersion(_),
                )) => {
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::UnsupportedGame));
                }
                Err(e) => {
                    let is_sig = matches!(
                        e,
                        rsm_core::RsmError::SignatureTampered(_)
                            | rsm_core::RsmError::PackRevoked(_)
                    );
                    let _ = tx.send(WorkerEvent::Finished(WorkerOutcome::BrokenPack {
                        file_name: format!("{}.rsmstage", stage.stage_id),
                        reason: e.to_string(),
                        is_signature_tampered: is_sig,
                    }));
                }
            }
        });
    }

    fn poll_worker(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.catalog_refresh_rx {
            match rx.try_recv() {
                Ok(snapshot) => {
                    self.catalog_refresh_rx = None;
                    self.state.catalog = snapshot;
                    self.state.catalog_loading = false;
                    self.apply_update_hints_to_stages();
                    ctx.request_repaint();
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.catalog_refresh_rx = None;
                    self.state.catalog_loading = false;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }

        let mut finished: Option<WorkerOutcome> = None;
        let mut disconnected = false;
        if let Some(rx) = &self.worker_rx {
            loop {
                match rx.try_recv() {
                    Ok(WorkerEvent::Progress(prog)) => {
                        self.state.screen = ScreenState::WorkingProgress(prog);
                    }
                    Ok(WorkerEvent::Finished(outcome)) => {
                        finished = Some(outcome);
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint();
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if disconnected {
            self.worker_rx = None;
            self.refresh_from_disk();
        }
        if let Some(outcome) = finished {
            self.worker_rx = None;
            match outcome {
                WorkerOutcome::InstallOk {
                    banner,
                    warnings,
                    open_next_queued,
                } => {
                    self.state.success_banner = Some(banner);
                    self.state.status_note = if warnings.is_empty() {
                        None
                    } else {
                        Some(format!("Foreign merge notice: {}", warnings.join(" | ")))
                    };
                    self.refresh_from_disk();
                    if open_next_queued {
                        self.open_next_queued_pack();
                    }
                }
                WorkerOutcome::RemoveOk { stage_name } => {
                    self.state.success_banner = Some(SuccessBanner {
                        headline:
                            "STAGE REMOVED & REGISTRY UPDATED \u{2014} Safe to launch Assetto Corsa Rally!"
                                .to_string(),
                        detail: format!("Removed {stage_name} cleanly from ~mods."),
                    });
                    self.refresh_from_disk();
                }
                WorkerOutcome::RebuildOk { banner, warnings } => {
                    self.state.success_banner = Some(banner);
                    self.state.status_note = if warnings.is_empty() {
                        None
                    } else {
                        Some(format!("Foreign merge notice: {}", warnings.join(" | ")))
                    };
                    self.refresh_from_disk();
                }
                WorkerOutcome::LegacyConflict {
                    pack_path,
                    stage_desc,
                } => {
                    self.open_legacy_conflict_screen(Some(pack_path), Some(stage_desc));
                }
                WorkerOutcome::UnsupportedGame => {
                    self.pending_pack_queue.clear();
                    self.state.unsupported_game = Some(UnsupportedVersionBanner {
                        detected_build_id: self
                            .state
                            .game_build_id
                            .clone()
                            .unwrap_or_else(|| "unknown".to_string()),
                        verified_build_id: "26756580".to_string(),
                    });
                    self.state.screen = ScreenState::StageList;
                }
                WorkerOutcome::BrokenPack {
                    file_name,
                    reason,
                    is_signature_tampered,
                } => {
                    self.pending_pack_queue.clear();
                    self.state.screen = ScreenState::BrokenPack(BrokenPackView {
                        file_name,
                        technical_reason: reason,
                        is_signature_tampered,
                    });
                }
                WorkerOutcome::RecipeToolsNeeded {
                    stage_name,
                    guidance,
                    tools_dir,
                } => {
                    self.pending_pack_queue.clear();
                    self.state.recipe_tools_modal = Some((stage_name, guidance, tools_dir));
                    self.refresh_from_disk();
                }
                WorkerOutcome::CatalogOpenPreview(pack_path) => {
                    self.refresh_from_disk();
                    self.open_pack_preview(pack_path);
                }
                WorkerOutcome::ErrorNote(msg) => {
                    self.state.status_note = Some(msg);
                    self.refresh_from_disk();
                }
            }
        }
    }

    fn set_foreign_included(&mut self, stem: &str, included: bool) {
        self.settings
            .included_foreign_stems
            .retain(|s| !s.eq_ignore_ascii_case(stem));
        if included {
            self.settings.included_foreign_stems.push(stem.to_string());
        }
        let _ = save_settings(&self.settings);
        self.refresh_from_disk();
    }

    fn toggle_foreign_parked(&mut self, stem: &str, park: bool) {
        if self.headless_mode || self.state.game_running {
            return;
        }
        let Some(mgr) = self.stage_manager() else {
            return;
        };
        match mgr.set_foreign_pack_parked(stem, park) {
            Ok(moved) => {
                if park {
                    self.settings
                        .included_foreign_stems
                        .retain(|s| !s.eq_ignore_ascii_case(stem));
                    let _ = save_settings(&self.settings);
                }
                let verb = if park { "Parked (.rsm-off)" } else { "Re-enabled" };
                self.state.status_note = Some(format!(
                    "{verb} {stem} ({} file(s)). Click REBUILD REGISTRY to apply to ACR menus.",
                    moved.len()
                ));
                self.refresh_from_disk();
            }
            Err(e) => {
                self.state.status_note = Some(format!("Could not toggle {stem}: {e}"));
                self.refresh_from_disk();
            }
        }
    }

    fn execute_backup_legacy(&mut self, pending_pack: Option<PathBuf>) {
        let Some(mgr) = self.stage_manager() else {
            return;
        };
        match mgr.backup_legacy_files() {
            Ok(moved) => {
                self.state.status_note = Some(format!(
                    "Backed up {} legacy file(s) to ~mods\\_legacy_backup\\.",
                    moved.len()
                ));
                self.refresh_from_disk();
                if let Some(pack) = pending_pack {
                    self.open_pack_preview(pack);
                }
            }
            Err(e) => {
                self.state.status_note = Some(format!("Legacy backup failed: {e}"));
                self.refresh_from_disk();
            }
        }
    }

    fn pick_pack_dialog(&mut self) {
        if self.headless_mode {
            return;
        }
        if let Some(path) = rfd::FileDialog::new()
            .set_title("Select RSM Stage Pack (.rsmstage)")
            .add_filter("RSM Stage Pack", &["rsmstage"])
            .pick_file()
        {
            self.open_pack_preview(path);
        }
    }

    fn pick_game_folder_dialog(&mut self) {
        if self.headless_mode {
            return;
        }
        if let Some(folder) = rfd::FileDialog::new()
            .set_title("Select Assetto Corsa Rally Folder")
            .pick_folder()
        {
            if !folder.join("acr").join("Content").join("Paks").exists() {
                self.state.status_note = Some(format!(
                    "Selected folder does not contain acr\\Content\\Paks: {}",
                    folder.display()
                ));
                return;
            }
            self.settings.game_root = Some(folder);
            let _ = save_settings(&self.settings);
            self.state.status_note = Some("Updated Assetto Corsa Rally folder.".to_string());
            self.refresh_from_disk();
        }
    }

    fn handle_dropped_paths(&mut self, dropped: Vec<PathBuf>) {
        if dropped.is_empty() {
            return;
        }
        let (packs, others): (Vec<PathBuf>, Vec<PathBuf>) = dropped.into_iter().partition(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rsmstage"))
        });
        if !others.is_empty() {
            let names: Vec<String> = others
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .collect();
            self.state.status_note = Some(format!(
                "Only .rsmstage stage packs can be added. Skipped: {}",
                names.join(", ")
            ));
        }
        for p in packs {
            self.pending_pack_queue.push_back(p);
        }
        if !matches!(
            self.state.screen,
            ScreenState::ActionPreview(_) | ScreenState::OpeningPack(_)
        ) {
            self.open_next_queued_pack();
        }
    }

    /// Core UI render entry point (shared identically between native `eframe` and headless PNG renderer).
    pub fn render_ui(&mut self, ctx: &egui::Context) {
        self.ensure_initialized(ctx);
        if !self.headless_mode {
            self.poll_worker(ctx);
            self.poll_manager_updater(ctx);
        }
        self.poll_opening(ctx);

        if let ScreenState::SelfCheckFailed { reason } = self.state.screen.clone() {
            self.render_self_check_failed(ctx, &reason);
            return;
        }

        // Drag-and-drop .rsmstage files (supports single or multi-file drop)
        let can_take_drop =
            !self.state.game_running && self.state.game_root.is_some() && self.worker_rx.is_none();
        if !self.headless_mode {
            self.state.drop_hover_files = if can_take_drop {
                ctx.input(|i| {
                    i.raw
                        .hovered_files
                        .iter()
                        .map(|f| {
                            f.path
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default()
                        })
                        .collect()
                })
            } else {
                Vec::new()
            };
        }
        if !self.headless_mode && can_take_drop {
            let dropped: Vec<PathBuf> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.clone())
                    .collect()
            });
            self.handle_dropped_paths(dropped);
        }

        // Keyboard shortcuts (Ctrl+O, Escape, F5, Delete)
        if !self.headless_mode {
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::O))
                && !self.state.game_running
                && self.state.game_root.is_some()
            {
                self.pick_pack_dialog();
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                if self.contact_sheet_modal.is_some() {
                    self.contact_sheet_modal = None;
                } else if matches!(self.state.screen, ScreenState::OpeningPack(_)) {
                    self.cancel_opening(true);
                } else if self.state.deep_link_stage_id.is_some() {
                    self.state.deep_link_stage_id = None;
                } else if self.state.recipe_tools_modal.is_some() {
                    self.state.recipe_tools_modal = None;
                } else if self.state.about_open {
                    self.state.about_open = false;
                } else if matches!(
                    self.state.screen,
                    ScreenState::CatalogBrowser
                        | ScreenState::ActionPreview(_)
                        | ScreenState::LegacyConflict(_)
                        | ScreenState::BrokenPack(_)
                ) {
                    self.pending_pack_queue.clear();
                    self.state.screen = ScreenState::StageList;
                }
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
                self.refresh_from_disk();
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete))
                && !self.state.game_running
            {
                if let Some(id) = self.state.selected_stage_id.clone() {
                    self.open_remove_preview(&id);
                }
            }
        }

        // 1. Top Bar (52px, subtle 3px French tricolour hairline + title + primary CTA)
        egui::TopBottomPanel::top("rsm_top_bar")
            .exact_height(TOP_BAR_HEIGHT)
            .frame(Frame::new().fill(BG_TOPBAR).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                self.render_top_bar(ui);
            });

        // 2. Game Path & Build Status Strip (36px — always shows detected ACR path + Change Folder...)
        egui::TopBottomPanel::top("rsm_path_strip")
            .exact_height(PATH_STRIP_HEIGHT)
            .frame(Frame::new().fill(BG_STRIP).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                self.render_path_strip(ui);
            });

        // 3. Sleek Right Utility Rail (224px — Storage bar + compact, tasteful Support QR card)
        egui::SidePanel::right("rsm_right_rail")
            .exact_width(RIGHT_RAIL_WIDTH)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(14, 14)),
            )
            .show(ctx, |ui| {
                self.render_right_rail(ui);
            });

        // 3b. Sticky bottom action bar for Action Preview (spans ONLY the main column,
        //     always visible & clickable at any window height while details scroll above)
        self.last_confirm_button_rect = None;
        if let ScreenState::ActionPreview(preview) = self.state.screen.clone() {
            egui::TopBottomPanel::bottom("rsm_action_preview_footer")
                .exact_height(ACTION_FOOTER_HEIGHT)
                .frame(
                    Frame::new()
                        .fill(BG_STRIP)
                        .inner_margin(Margin::symmetric(24, 10)),
                )
                .show(ctx, |ui| {
                    self.render_action_preview_footer(ui, preview);
                });
        }

        // 4. Main Dark Motorsport Stage Canvas (~79–81% of window width)
        let central_rect = egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG_BASE)
                    .inner_margin(Margin::symmetric(24, 18)),
            )
            .show(ctx, |ui| {
                self.render_main_sheet(ui);
            })
            .response
            .rect;

        // 4b. Drop zone while files are dragged over the window (paint only: no layout jump)
        if !self.state.drop_hover_files.is_empty() {
            self.render_drop_overlay(ctx, central_rect);
        }

        // 5. About Modal Overlay
        if self.state.about_open {
            self.render_about_overlay(ctx);
        }

        // 6. Contact Sheet Preview Overlay
        if self.contact_sheet_modal.is_some() {
            self.render_contact_sheet_overlay(ctx);
        }

        // 7. Deep-Link Confirmation Overlay (`rsm-manager://install/<stage_id>`)
        if self.state.deep_link_stage_id.is_some() {
            self.render_deep_link_confirm_overlay(ctx);
        }

        // 8. Clean-Room Recipe Pack Missing Tools Guidance Overlay
        if self.state.recipe_tools_modal.is_some() {
            self.render_recipe_tools_overlay(ctx);
        }
    }

    fn render_top_bar(&mut self, ui: &mut Ui) {
        let bar_rect = ui.max_rect();
        // Subtle 3px French tricolour hairline across top edge
        let tri_rect = Rect::from_min_max(
            bar_rect.min,
            Pos2::new(bar_rect.max.x, bar_rect.min.y + 3.0),
        );
        draw_tricolour_bar(ui.painter(), tri_rect);

        // 1px bottom border
        ui.painter().line_segment(
            [
                Pos2::new(bar_rect.min.x, bar_rect.max.y - 1.0),
                Pos2::new(bar_rect.max.x, bar_rect.max.y - 1.0),
            ],
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );

        ui.add_space(9.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            if let Some(icon_tex) = &self.app_icon_texture {
                ui.add(egui::Image::new((icon_tex.id(), Vec2::splat(30.0))));
            }
            ui.add_space(10.0);

            ui.label(
                RichText::new("RSM STAGE")
                    .font(font_black(16.5))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            ui.label(RichText::new("MANAGER").font(font_black(16.5)).color(GOLD));

            if self.state.offline_mode {
                ui.add_space(12.0);
                render_pill(ui, "OFFLINE", SURFACE_ELEVATED, TEXT_MUTED, BORDER_SUBTLE);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(16.0);
                let about_resp = compact_button(ui, "ABOUT", 32.0, true);
                about_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        "About RSM Stage Manager",
                    )
                });
                if about_resp.clicked() {
                    self.state.about_open = !self.state.about_open;
                }

                ui.add_space(8.0);
                let upd_enabled =
                    !self.state.manager_update_checking && !self.state.manager_update_applying;
                let upd_lbl = if self.state.manager_update_checking {
                    "CHECKING..."
                } else if self.state.manager_update_available.is_some() {
                    "UPDATE !"
                } else {
                    "UPDATES"
                };
                let upd_resp = compact_button(ui, upd_lbl, 32.0, upd_enabled);
                upd_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        upd_enabled,
                        "Check for RSM Stage Manager updates",
                    )
                });
                if upd_resp.clicked() && !self.headless_mode {
                    if self.state.manager_update_available.is_some()
                        && self.state.manager_update_dismissed
                    {
                        self.state.manager_update_dismissed = false;
                    } else {
                        self.start_manager_update_check(true);
                    }
                }

                ui.add_space(8.0);
                let in_catalog = matches!(self.state.screen, ScreenState::CatalogBrowser);
                let browse_lbl = if in_catalog {
                    "INSTALLED STAGES"
                } else {
                    "BROWSE STAGES >"
                };
                let browse_resp = compact_button(ui, browse_lbl, 32.0, true);
                browse_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        if in_catalog {
                            "Switch to installed stages list"
                        } else {
                            "Browse verified community stage catalog"
                        },
                    )
                });
                if browse_resp.clicked() && !self.headless_mode {
                    if in_catalog {
                        self.state.screen = ScreenState::StageList;
                    } else {
                        self.state.screen = ScreenState::CatalogBrowser;
                        if self.state.catalog.stages.is_empty() && !self.state.catalog_loading {
                            self.start_catalog_refresh();
                        }
                    }
                }

                ui.add_space(8.0);
                let can_add = self.state.game_root.is_some()
                    && !self.state.game_running
                    && self.state.mod_conflict.is_none()
                    && self.state.unsupported_game.is_none()
                    && !matches!(
                        self.state.screen,
                        ScreenState::WorkingProgress(_) | ScreenState::JournalRecovery(_)
                    );
                let add_resp = primary_button(ui, "+ ADD STAGE", 34.0, can_add);
                add_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        can_add,
                        "Add stage pack (.rsmstage)",
                    )
                });
                if add_resp.clicked() {
                    self.pick_pack_dialog();
                }
            });
        });
    }

    fn render_path_strip(&mut self, ui: &mut Ui) {
        let strip_rect = ui.max_rect();
        ui.painter().line_segment(
            [
                Pos2::new(strip_rect.min.x, strip_rect.max.y - 1.0),
                Pos2::new(strip_rect.max.x, strip_rect.max.y - 1.0),
            ],
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );

        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);

            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            let dot_color = if self.state.game_root.is_some() {
                if self.state.game_running {
                    AMBER_FG
                } else {
                    STATUS_OK
                }
            } else {
                AMBER_FG
            };
            ui.painter().circle_filled(dot_rect.center(), 4.0, dot_color);
            ui.add_space(6.0);

            if let Some(root) = &self.state.game_root {
                ui.label(
                    RichText::new("ACR FOLDER")
                        .font(font_extrabold(10.5))
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                // Shorten the path on narrow windows so it never runs into the BUILD pill and the
                // CHANGE FOLDER / REFRESH buttons (about 7 px per mono character; ~420 px reserved).
                let path_chars = ((ui.available_width() - 420.0) / 7.0).clamp(16.0, 58.0) as usize;
                let display_path = compact_display_path(root, path_chars);
                let path_lbl = ui.label(
                    RichText::new(display_path)
                        .font(font_mono(11.5))
                        .color(TEXT_SECONDARY),
                );
                path_lbl.on_hover_text(root.display().to_string());

                if let Some(build) = &self.state.game_build_id {
                    ui.add_space(8.0);
                    render_pill(
                        ui,
                        &format!("BUILD {build}"),
                        SURFACE_INSET,
                        TEXT_MUTED,
                        BORDER_SUBTLE,
                    );
                }
            } else {
                ui.label(
                    RichText::new("ACR FOLDER")
                        .font(font_extrabold(10.5))
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Not detected — select your Assetto Corsa Rally folder")
                        .font(font_regular(12.0))
                        .color(AMBER_FG),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(16.0);
                if compact_button(ui, "REFRESH", 26.0, true).clicked() && !self.headless_mode {
                    self.refresh_from_disk();
                }
                ui.add_space(6.0);
                let folder_btn_lbl = if self.state.game_root.is_some() {
                    "CHANGE FOLDER..."
                } else {
                    "LOCATE FOLDER..."
                };
                if compact_button(ui, folder_btn_lbl, 26.0, !self.state.game_running).clicked() {
                    self.pick_game_folder_dialog();
                }
            });
        });
    }

    fn render_right_rail(&mut self, ui: &mut Ui) {
        // Subtle 1px left divider line
        let rect = ui.max_rect();
        ui.painter().line_segment(
            [
                Pos2::new(rect.min.x - 14.0, rect.min.y - 14.0),
                Pos2::new(rect.min.x - 14.0, rect.max.y + 14.0),
            ],
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );

        let stage_count = self.state.stages.len();
        let stage_word = if stage_count == 1 { "STAGE" } else { "STAGES" };
        let total_rsm_bytes: u64 = self.state.stages.iter().map(|s| s.size_bytes).sum();

        // The Support card is pinned to the bottom of the rail and never scrolls out of sight.
        // Its height is measured every frame (kept in egui memory) so the storage area above it
        // gets exactly the rest of the rail and scrolls on its own on short windows.
        let rail_rect = ui.available_rect_before_wrap();
        let kofi_h_id = ui.id().with("rsm_kofi_card_measured_h");
        let kofi_h = ui
            .ctx()
            .data(|d| d.get_temp::<f32>(kofi_h_id))
            .unwrap_or(KOFI_CARD_EST_H);
        let rail_gap = 14.0;
        let storage_max_h = (rail_rect.height() - kofi_h - rail_gap).max(RAIL_STORAGE_MIN_H);

        ScrollArea::vertical()
            .id_salt("rsm_right_rail_scroll")
            .max_height(storage_max_h)
            .auto_shrink([false, true])
            .show(ui, |ui| {

                // Compact Storage Card with sleek usage bar
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("STORAGE")
                                .font(font_extrabold(10.5))
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{stage_count} {stage_word}"))
                                    .font(font_mono_bold(13.0))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(
                                    RichText::new(format_gb(total_rsm_bytes))
                                        .font(font_mono_bold(13.0))
                                        .color(GOLD),
                                );
                            });
                        });

                        ui.add_space(8.0);
                        // Visual storage usage bar (RSM stages vs remaining free space on target drive)
                        let (bar_rect, _) = ui
                            .allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
                        ui.painter().rect_filled(bar_rect, 3.0, SURFACE_INSET);
                        let denom = total_rsm_bytes.saturating_add(self.state.drive_free_bytes);
                        if denom > 0 && total_rsm_bytes > 0 {
                            let frac = (total_rsm_bytes as f32 / denom as f32).clamp(0.06, 1.0);
                            let fill_rect = Rect::from_min_size(
                                bar_rect.min,
                                Vec2::new(bar_rect.width() * frac, bar_rect.height()),
                            );
                            ui.painter().rect_filled(fill_rect, 3.0, GOLD);
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if self.state.game_root.is_some() {
                                ui.label(
                                    RichText::new(format!("FREE ({})", self.state.drive_label))
                                        .font(font_mono(10.5))
                                        .color(TEXT_MUTED),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_gb(self.state.drive_free_bytes))
                                            .font(font_mono(10.5))
                                            .color(TEXT_SECONDARY),
                                    );
                                });
                            } else {
                                ui.label(
                                    RichText::new("DRIVE NOT SET")
                                        .font(font_mono(10.5))
                                        .color(TEXT_MUTED),
                                );
                            }
                        });

                        if let Some(mods_dir) = self.state.mods_dir.clone() {
                            ui.add_space(10.0);
                            let can_rebuild = !self.state.game_running
                                && self.worker_rx.is_none()
                                && self.state.unsupported_game.is_none();
                            let rebuild_btn = ui
                                .scope(|ui| {
                                    ui.spacing_mut().button_padding = Vec2::new(8.0, 6.0);
                                    ui.add_sized(
                                        Vec2::new(ui.available_width(), 28.0),
                                        egui::Button::new(
                                            RichText::new("REBUILD REGISTRY")
                                                .font(font_extrabold(11.0))
                                                .color(if can_rebuild { GOLD } else { TEXT_MUTED }),
                                        )
                                        .fill(if can_rebuild {
                                            GOLD_SUBTLE_BG
                                        } else {
                                            SURFACE_INSET
                                        })
                                        .stroke(Stroke::new(
                                            1.0_f32,
                                            if can_rebuild {
                                                GOLD_BORDER
                                            } else {
                                                BORDER_SUBTLE
                                            },
                                        ))
                                        .corner_radius(CornerRadius::same(4))
                                        .sense(if can_rebuild {
                                            Sense::click()
                                        } else {
                                            Sense::hover()
                                        }),
                                    )
                                })
                                .inner;
                            if rebuild_btn.clicked() && can_rebuild {
                                self.request_rebuild_registry();
                            }

                            ui.add_space(6.0);
                            let open_btn = ui
                                .scope(|ui| {
                                    ui.spacing_mut().button_padding = Vec2::new(8.0, 6.0);
                                    ui.add_sized(
                                        Vec2::new(ui.available_width(), 28.0),
                                        egui::Button::new(
                                            RichText::new("OPEN ~MODS FOLDER")
                                                .font(font_extrabold(11.0))
                                                .color(TEXT_PRIMARY),
                                        )
                                        .fill(SURFACE_ELEVATED)
                                        .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                        .corner_radius(CornerRadius::same(4)),
                                    )
                                })
                                .inner;
                            if open_btn.clicked() && !self.headless_mode {
                                let _ = std::fs::create_dir_all(&mods_dir);
                                open_folder(&mods_dir);
                            }
                        }
                    });

            });

        let kofi_top = (rail_rect.max.y - kofi_h).max(ui.cursor().min.y + rail_gap);
        let kofi_rect = Rect::from_min_max(
            Pos2::new(rail_rect.min.x, kofi_top),
            Pos2::new(rail_rect.max.x, kofi_top + kofi_h.max(1.0)),
        );
        let measured_h = ui
            .allocate_new_ui(egui::UiBuilder::new().max_rect(kofi_rect), |ui| {
                self.render_compact_kofi_card(ui)
            })
            .inner;
        if (measured_h - kofi_h).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(kofi_h_id, measured_h));
            ui.ctx().request_repaint();
        }
    }

    /// Tasteful, compact, restrained Support card (exact 99x99 NEAREST QR inside crisp 109x109 white square).
    /// Returns the card's outer height, used to pin it to the bottom of the rail.
    fn render_compact_kofi_card(&self, ui: &mut Ui) -> f32 {
        let card_resp = Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin {
                left: 12,
                right: 12,
                top: 12,
                bottom: 10,
            })
            .show(ui, |ui| {
                let inner_w = ui.available_width();
                ui.set_width(inner_w);
                ui.vertical_centered(|ui| {
                    // Subtle attribution line (references canonical creator_line_str())
                    let _ = creator_line_str();
                    ui.label(
                        RichText::new("SUPPORT RALLY STUDIO MAKER")
                            .font(font_extrabold(9.5))
                            .color(TEXT_MUTED),
                    );
                    ui.add_space(8.0);

                    // Exact square white quiet zone (5px padding around 99x99 integer-scaled QR = 109x109)
                    let qr_box = QR_DISPLAY_PX + 10.0;
                    ui.allocate_ui_with_layout(
                        Vec2::splat(qr_box),
                        Layout::centered_and_justified(egui::Direction::TopDown),
                        |ui| {
                            Frame::new()
                                .fill(PURE_WHITE)
                                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(Margin::same(5))
                                .show(ui, |ui| {
                                    if let Some(tex) = &self.qr_texture {
                                        let img = egui::Image::new((
                                            tex.id(),
                                            Vec2::splat(QR_DISPLAY_PX),
                                        ));
                                        let resp = ui.add(img);
                                        resp.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::WidgetType::Image,
                                                true,
                                                "QR code for https://ko-fi.com/cortomaltess",
                                            )
                                        });
                                    }
                                });
                        },
                    );

                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(kofi_cta_str())
                            .font(font_regular(10.5))
                            .color(TEXT_SECONDARY),
                    );
                    ui.add_space(4.0);

                    let url = kofi_url_str();
                    let display_url = url.strip_prefix("https://").unwrap_or(url);
                    let link_resp = ui.add(
                        egui::Button::new(
                            RichText::new(display_url)
                                .font(font_mono_bold(11.0))
                                .color(GOLD)
                                .underline(),
                        )
                        // One line, never broken at the hyphen in "ko-fi" (was showing "ko-").
                        .wrap_mode(egui::TextWrapMode::Truncate)
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .frame(false),
                    );
                    link_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Link,
                            true,
                            "Open https://ko-fi.com/cortomaltess in browser",
                        )
                    });
                    if link_resp.clicked() && !self.headless_mode {
                        open_https_url(url);
                    }
                });
            });

        // Subtle 2px warm rally-gold accent line along the top edge of the support card
        let c_rect = card_resp.response.rect;
        let accent = Rect::from_min_max(
            Pos2::new(c_rect.min.x + 1.0, c_rect.min.y),
            Pos2::new(c_rect.max.x - 1.0, c_rect.min.y + 2.0),
        );
        ui.painter().rect_filled(accent, 1.0, GOLD);
        c_rect.height()
    }

    fn render_main_sheet(&mut self, ui: &mut Ui) {
        let scroll_id = match &self.state.screen {
            ScreenState::FirstStart { .. } => "rsm_scroll_first_start",
            ScreenState::GameNotFound { .. } => "rsm_scroll_game_not_found",
            ScreenState::StageList => {
                if self.state.stages.is_empty() {
                    "rsm_scroll_empty_state"
                } else {
                    "rsm_scroll_stage_list"
                }
            }
            ScreenState::CatalogBrowser => "rsm_scroll_catalog_browser",
            ScreenState::ActionPreview(_) => "rsm_scroll_action_preview",
            ScreenState::WorkingProgress(_) => "rsm_scroll_working_progress",
            ScreenState::JournalRecovery(_) => "rsm_scroll_journal_recovery",
            ScreenState::LegacyConflict(_) => "rsm_scroll_legacy_conflict",
            ScreenState::BrokenPack(_) => "rsm_scroll_broken_pack",
            ScreenState::OpeningPack(_) => "rsm_scroll_opening_pack",
            ScreenState::SelfCheckFailed { .. } => "rsm_scroll_self_check_failed",
        };

        let scroll_out = ScrollArea::vertical()
            .id_salt(scroll_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.render_main_sheet_contents(ui);
            });
        self.last_main_scroll_offset_y = scroll_out.state.offset.y;
    }

    fn render_manager_update_banner(&mut self, ui: &mut Ui) {
        let Some(manifest) = self.state.manager_update_available.clone() else {
            return;
        };
        if self.state.manager_update_dismissed && self.state.manager_update_error.is_none() {
            return;
        }

        let mut click_update = false;
        let mut click_download_page = false;
        let mut click_later = false;

        let applying = self.state.manager_update_applying;
        let busy_with_stage = self.worker_rx.is_some() || self.open_rx.is_some();
        let can_apply = !applying && !busy_with_stage;
        let has_error = self.state.manager_update_error.is_some();

        let (bg, border, accent) = if has_error {
            (ALERT_BG, ALERT_BORDER, ALERT_FG)
        } else {
            (GOLD_SUBTLE_BG, GOLD_BORDER, GOLD)
        };

        let frame_resp = Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin {
                left: 16,
                right: 12,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    render_pill(
                        ui,
                        if has_error {
                            "UPDATE ERROR"
                        } else {
                            "UPDATE AVAILABLE"
                        },
                        SURFACE_ELEVATED,
                        accent,
                        border,
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "RSM STAGE MANAGER v{} AVAILABLE  (CURRENT v{})",
                            manifest.version,
                            env!("CARGO_PKG_VERSION")
                        ))
                        .font(font_black(12.5))
                        .color(TEXT_PRIMARY),
                    );
                });

                if !manifest.notes.is_empty() && !has_error {
                    ui.add_space(4.0);
                    for note in manifest.notes.iter().take(3) {
                        ui.label(
                            RichText::new(format!("\u{2022}  {note}"))
                                .font(font_regular(12.0))
                                .color(TEXT_SECONDARY),
                        );
                    }
                }

                if applying {
                    ui.add_space(6.0);
                    let status = self
                        .state
                        .manager_update_status
                        .as_deref()
                        .unwrap_or("Downloading, verifying SHA-256, and staging update...");
                    ui.label(RichText::new(status).font(font_mono(11.5)).color(GOLD));
                } else if let Some(err) = &self.state.manager_update_error {
                    ui.add_space(6.0);
                    ui.label(RichText::new(err).font(font_regular(12.0)).color(ALERT_FG));
                } else if busy_with_stage {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Finish the active stage operation before updating.")
                            .font(font_regular(11.5))
                            .color(TEXT_MUTED),
                    );
                }

                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    let update_lbl = if applying {
                        "UPDATING..."
                    } else if has_error {
                        "RETRY UPDATE"
                    } else {
                        "UPDATE NOW"
                    };
                    if primary_button(ui, update_lbl, 30.0, can_apply).clicked() {
                        click_update = true;
                    }
                    ui.add_space(6.0);
                    if secondary_button(ui, "DOWNLOAD PAGE", 30.0, true).clicked() {
                        click_download_page = true;
                    }
                    ui.add_space(6.0);
                    if compact_button(ui, "LATER", 30.0, !applying).clicked() {
                        click_later = true;
                    }
                });
            });

        let b_rect = frame_resp.response.rect;
        let left_bar = Rect::from_min_max(
            Pos2::new(b_rect.min.x, b_rect.min.y + 3.0),
            Pos2::new(b_rect.min.x + 3.0, b_rect.max.y - 3.0),
        );
        ui.painter().rect_filled(left_bar, 1.5, accent);

        if click_update && !self.headless_mode {
            self.start_manager_update_apply(manifest);
        } else if click_download_page && !self.headless_mode {
            open_https_url(DOWNLOAD_PAGE_URL);
        } else if click_later {
            self.state.manager_update_dismissed = true;
            self.state.manager_update_error = None;
        }
        ui.add_space(10.0);
    }

    fn render_main_sheet_contents(&mut self, ui: &mut Ui) {
        // Non-intrusive Stage Manager self-update prompt (when a newer version is available)
        self.render_manager_update_banner(ui);

        // Prominent green confirmation banner (INSTALLED & REGISTERED / REGISTRY REBUILT)
        if let Some(success) = self.state.success_banner.clone() {
            let mut dismiss = false;
            let frame_resp = Frame::new()
                .fill(OK_BG)
                .stroke(Stroke::new(1.0_f32, OK_BORDER))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin {
                    left: 16,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    let total_w = ui.available_width();
                    let text_w = (total_w - 48.0).max(220.0);
                    ui.horizontal(|ui| {
                        let (tick_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        ui.painter().circle_filled(tick_rect.center(), 9.0, OK_FG);
                        draw_tick(ui.painter(), tick_rect.center(), 10.0, OK_BG);
                        ui.add_space(6.0);
                        ui.allocate_ui_with_layout(
                            Vec2::new(text_w - 28.0, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(text_w - 28.0);
                                ui.label(
                                    RichText::new(&success.headline)
                                        .font(font_black(12.5))
                                        .color(OK_FG),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(&success.detail)
                                        .font(font_regular(12.0))
                                        .color(TEXT_PRIMARY),
                                );
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "\u{00d7}", 24.0, true).clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
            let b_rect = frame_resp.response.rect;
            let left_bar = Rect::from_min_max(
                Pos2::new(b_rect.min.x, b_rect.min.y + 3.0),
                Pos2::new(b_rect.min.x + 3.0, b_rect.max.y - 3.0),
            );
            ui.painter().rect_filled(left_bar, 1.5, OK_FG);
            if dismiss {
                self.state.success_banner = None;
            }
            ui.add_space(10.0);
        }

        // Inline prompt when rebuilding/installing while un-included active foreign registries exist
        if let Some(prompt) = self.state.rebuild_prompt.clone() {
            let list = prompt.active_foreign_stems.join(", ");
            let mut action_include = false;
            let mut action_park = false;
            let mut action_cancel = false;
            Frame::new()
                .fill(INFO_BG)
                .stroke(Stroke::new(1.0_f32, INFO_BORDER))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("OTHER STAGE REGISTRIES DETECTED IN ~MODS")
                            .font(font_black(12.5))
                            .color(INFO_FG),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Include detected foreign stage pack(s) ({list}) inside RSM's merged registry, or park them non-destructively (.rsm-off)?"
                        ))
                        .font(font_regular(12.5))
                        .color(TEXT_PRIMARY),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if primary_button(ui, "INCLUDE FOREIGN & MERGE", 32.0, true).clicked() {
                            action_include = true;
                        }
                        ui.add_space(6.0);
                        if secondary_button(ui, "PARK FOREIGN (.rsm-off) & CONTINUE", 32.0, true)
                            .clicked()
                        {
                            action_park = true;
                        }
                        ui.add_space(6.0);
                        if compact_button(ui, "CANCEL", 32.0, true).clicked() {
                            action_cancel = true;
                        }
                    });
                });
            if action_include {
                for stem in &prompt.active_foreign_stems {
                    if !self
                        .settings
                        .included_foreign_stems
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(stem))
                    {
                        self.settings.included_foreign_stems.push(stem.clone());
                    }
                }
                let _ = save_settings(&self.settings);
                self.state.rebuild_prompt = None;
                self.refresh_from_disk();
                if let Some(pack) = prompt.pending_pack {
                    self.open_pack_preview(pack);
                } else {
                    self.start_rebuild_registry_worker();
                }
            } else if action_park {
                if let Some(mgr) = self.stage_manager() {
                    for stem in &prompt.active_foreign_stems {
                        let _ = mgr.set_foreign_pack_parked(stem, true);
                    }
                }
                self.state.rebuild_prompt = None;
                self.refresh_from_disk();
                if let Some(pack) = prompt.pending_pack {
                    self.open_pack_preview(pack);
                } else {
                    self.start_rebuild_registry_worker();
                }
            } else if action_cancel {
                self.state.rebuild_prompt = None;
            }
            ui.add_space(10.0);
        }

        // Persistent banners (Game Running, Mod Conflict, ACR Daily info, Unsupported Version, Status Note)
        if self.state.game_running {
            let (primary, _) = self.render_status_banner(
                ui,
                AMBER_BG,
                AMBER_BORDER,
                AMBER_FG,
                "ASSETTO CORSA RALLY IS RUNNING",
                "Close the game before installing, updating, or removing stages.",
                Some(("RECHECK NOW", false)),
                None,
            );
            if primary && !self.headless_mode {
                self.refresh_from_disk();
            }
            ui.add_space(10.0);
        }

        if let Some(conflict) = self.state.mod_conflict.clone() {
            let list = conflict.conflicting_files.join(", ");
            let (open_clicked, recheck_clicked) = self.render_status_banner(
                ui,
                ALERT_BG,
                ALERT_BORDER,
                ALERT_FG,
                "COMPETING MENU REGISTRY DETECTED",
                &format!(
                    "Conflicting file(s) in ~mods: {list}. ACR loads only one menu registry at a time; remove conflicting registry mods to continue."
                ),
                Some(("OPEN ~MODS", true)),
                Some("RECHECK"),
            );
            if open_clicked && !self.headless_mode {
                open_folder(&conflict.mods_dir);
            }
            if recheck_clicked && !self.headless_mode {
                self.refresh_from_disk();
            }
            ui.add_space(10.0);
        }

        if let Some(notice) = self.state.acr_daily_notice.clone() {
            self.render_status_banner(
                ui,
                INFO_BG,
                INFO_BORDER,
                INFO_FG,
                "ACR DAILY COEXISTENCE ACTIVE",
                &notice,
                None,
                None,
            );
            ui.add_space(10.0);
        }

        if let Some(ver) = self.state.unsupported_game.clone() {
            let (recheck, _) = self.render_status_banner(
                ui,
                AMBER_BG,
                AMBER_BORDER,
                AMBER_FG,
                "GAME UPDATED — MANAGER UPDATE NEEDED",
                &format!(
                    "Detected ACR build {} (last verified {}). Registry rebuild is paused so stock menus stay intact.",
                    ver.detected_build_id, ver.verified_build_id
                ),
                Some(("RECHECK", false)),
                None,
            );
            if recheck && !self.headless_mode {
                self.refresh_from_disk();
            }
            ui.add_space(10.0);
        }

        if let Some(note) = self.state.status_note.clone() {
            let mut dismiss = false;
            Frame::new()
                .fill(SURFACE_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(&note)
                                .font(font_regular(12.5))
                                .color(TEXT_PRIMARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if compact_button(ui, "DISMISS", 24.0, true).clicked() {
                                dismiss = true;
                            }
                        });
                    });
                });
            if dismiss {
                self.state.status_note = None;
            }
            ui.add_space(10.0);
        }

        match self.state.screen.clone() {
            ScreenState::FirstStart { .. } => self.render_first_start(ui),
            ScreenState::GameNotFound { last_checked } => {
                self.render_game_not_found(ui, &last_checked);
            }
            ScreenState::StageList => {
                if self.state.stages.is_empty() {
                    self.render_empty_state(ui);
                } else {
                    self.render_stage_list(ui);
                }
            }
            ScreenState::CatalogBrowser => self.render_catalog_browser(ui),
            ScreenState::ActionPreview(preview) => self.render_action_preview(ui, preview),
            ScreenState::WorkingProgress(prog) => self.render_progress(ui, &prog),
            ScreenState::JournalRecovery(rec) => self.render_journal_recovery(ui, &rec),
            ScreenState::LegacyConflict(lc) => self.render_legacy_conflict(ui, lc),
            ScreenState::BrokenPack(bp) => self.render_broken_pack(ui, &bp),
            ScreenState::OpeningPack(op) => self.render_opening_pack(ui, &op),
            ScreenState::SelfCheckFailed { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_status_banner(
        &mut self,
        ui: &mut Ui,
        bg: Color32,
        border: Color32,
        accent: Color32,
        headline: &str,
        body: &str,
        primary_action: Option<(&str, bool)>,
        secondary_action: Option<&str>,
    ) -> (bool, bool) {
        let mut primary_clicked = false;
        let mut secondary_clicked = false;

        let frame_resp = Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.0_f32, border))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin {
                left: 16,
                right: 12,
                top: 10,
                bottom: 10,
            })
            .show(ui, |ui| {
                let total_w = ui.available_width();
                let mut reserve_w = 0.0_f32;
                if let Some((lbl, _)) = primary_action {
                    reserve_w += (lbl.len() as f32 * 8.0 + 36.0).max(100.0);
                }
                if let Some(lbl) = secondary_action {
                    reserve_w += (lbl.len() as f32 * 8.0 + 36.0).max(88.0) + 8.0;
                }
                let text_w = if reserve_w > 0.0 {
                    (total_w - reserve_w - 14.0).max(200.0)
                } else {
                    total_w
                };

                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        Vec2::new(text_w, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_max_width(text_w);
                            ui.label(RichText::new(headline).font(font_black(12.5)).color(accent));
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(body)
                                    .font(font_regular(12.5))
                                    .color(TEXT_PRIMARY),
                            );
                        },
                    );
                    if primary_action.is_some() || secondary_action.is_some() {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(sec_label) = secondary_action {
                                if compact_button(ui, sec_label, 30.0, true).clicked() {
                                    secondary_clicked = true;
                                }
                                ui.add_space(6.0);
                            }
                            if let Some((btn_label, is_primary)) = primary_action {
                                let resp = if is_primary {
                                    primary_button(ui, btn_label, 32.0, true)
                                } else {
                                    compact_button(ui, btn_label, 30.0, true)
                                };
                                if resp.clicked() {
                                    primary_clicked = true;
                                }
                            }
                        });
                    }
                });
            });

        // Clean 3px left accent bar inside the banner
        let b_rect = frame_resp.response.rect;
        let left_bar = Rect::from_min_max(
            Pos2::new(b_rect.min.x, b_rect.min.y + 3.0),
            Pos2::new(b_rect.min.x + 3.0, b_rect.max.y - 3.0),
        );
        ui.painter().rect_filled(left_bar, 1.5, accent);

        (primary_clicked, secondary_clicked)
    }

    fn render_first_start(&mut self, ui: &mut Ui) {
        self.draw_section_header(ui, "LOOKING FOR ASSETTO CORSA RALLY...");
        ui.add_space(10.0);
        ui.label(
            RichText::new("Scanning Windows Registry and Steam libraries for AppID 3917090.")
                .font(font_regular(13.5))
                .color(TEXT_SECONDARY),
        );
        ui.add_space(12.0);
        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if let ScreenState::FirstStart { probe_path } = &self.state.screen {
                    ui.label(
                        RichText::new(probe_path)
                            .font(font_mono(12.0))
                            .color(TEXT_MUTED),
                    );
                }
            });
        ui.add_space(16.0);
        if secondary_button(ui, "LOCATE MANUALLY", 36.0, true).clicked() {
            self.pick_game_folder_dialog();
        }
    }

    fn render_game_not_found(&mut self, ui: &mut Ui, last_checked: &str) {
        self.draw_section_header(ui, "ASSETTO CORSA RALLY NOT FOUND");
        ui.add_space(10.0);
        ui.label(
            RichText::new(
                "Select your Assetto Corsa Rally folder (the directory containing acr\\Content\\Paks).",
            )
            .font(font_regular(13.5))
            .color(TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        ui.label(
            RichText::new(format!("LAST CHECKED: {last_checked}"))
                .font(font_mono(11.5))
                .color(TEXT_MUTED),
        );
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            if primary_button(ui, "LOCATE ACR FOLDER...", 38.0, true).clicked() {
                self.pick_game_folder_dialog();
            }
            ui.add_space(8.0);
            if secondary_button(ui, "RECHECK", 38.0, true).clicked() {
                self.refresh_from_disk();
            }
        });
    }

    fn render_empty_state(&mut self, ui: &mut Ui) {
        self.draw_section_header(ui, "INSTALLED STAGES");
        ui.add_space(14.0);

        let avail = ui.available_size();
        let box_h = (avail.y - 24.0).clamp(250.0, 410.0);
        let drop_resp = Frame::new()
            .fill(SURFACE_INSET)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(28))
            .show(ui, |ui| {
                ui.set_min_size(Vec2::new(ui.available_width(), box_h));
                ui.with_layout(Layout::top_down(Align::Center), |ui| {
                    ui.add_space(34.0);
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    draw_drop_arrow(ui.painter(), icon_rect.center(), 40.0, TEXT_PRIMARY, GOLD);
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("NO CUSTOM STAGES INSTALLED")
                            .font(font_black(20.0))
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "Drop a .rsmstage file anywhere in this window, or choose one from your computer.",
                        )
                        .font(font_regular(13.5))
                        .color(TEXT_SECONDARY),
                    );
                    ui.add_space(20.0);
                    let can_add = !self.state.game_running;
                    ui.horizontal(|ui| {
                        let pair_w = 340.0;
                        let pad = ((ui.available_width() - pair_w) * 0.5).max(0.0);
                        ui.add_space(pad);
                        if primary_button(ui, "ADD .RSMSTAGE FILE", 40.0, can_add).clicked() {
                            self.pick_pack_dialog();
                        }
                        ui.add_space(8.0);
                        if secondary_button(ui, "BROWSE STAGES >", 40.0, true).clicked()
                            && !self.headless_mode
                        {
                            self.state.screen = ScreenState::CatalogBrowser;
                            if self.state.catalog.stages.is_empty() && !self.state.catalog_loading {
                                self.start_catalog_refresh();
                            }
                        }
                    });
                });
            });
        draw_dashed_rect(
            ui.painter(),
            drop_resp.response.rect.shrink(1.0),
            Stroke::new(1.5_f32, BORDER_STRONG),
            8.0,
            6.0,
        );

        if !self.state.foreign_stages.is_empty() {
            ui.add_space(16.0);
            self.render_foreign_stages_section(ui);
        }
    }

    fn render_security_pill(&self, ui: &mut Ui, status: &SignatureStatus) {
        match status {
            SignatureStatus::OfficialVerified { .. } => {
                render_pill(ui, "VERIFIED \u{00b7} OFFICIAL", OK_BG, OK_FG, OK_BORDER);
            }
            SignatureStatus::CatalogVerified { .. } => {
                render_pill(ui, "VERIFIED \u{00b7} CATALOG", OK_BG, OK_FG, OK_BORDER);
            }
            SignatureStatus::CommunitySigned { .. } => {
                render_pill(
                    ui,
                    "UNVERIFIED \u{00b7} UNTRUSTED KEY",
                    AMBER_BG,
                    AMBER_FG,
                    AMBER_BORDER,
                );
            }
            SignatureStatus::Unsigned => {
                render_pill(
                    ui,
                    "UNVERIFIED \u{00b7} EXTERNAL SOURCE",
                    AMBER_BG,
                    AMBER_FG,
                    AMBER_BORDER,
                );
            }
        }
    }

    /// Render a prominent Low-Accuracy Terrain pill badge when `terrain_accuracy.is_low_accuracy()`:
    /// amber for Grade B (e.g. 5 m DTM — no LiDAR) and red for Grade C (e.g. 30 m DEM — no LiDAR),
    /// with `terrain_accuracy.warning` attached as a hover tooltip.
    fn render_terrain_accuracy_pill(&self, ui: &mut Ui, ta: &TerrainAccuracy) {
        if !ta.is_low_accuracy() {
            return;
        }
        let (bg, fg, border) = if ta.is_grade_c() {
            (ALERT_BG, ALERT_FG, ALERT_BORDER)
        } else {
            (AMBER_BG, AMBER_FG, AMBER_BORDER)
        };
        let resp = render_pill(ui, &ta.display_badge(), bg, fg, border);
        if let Some(warning) = ta.display_warning() {
            resp.on_hover_text(warning);
        }
    }

    fn render_foreign_stages_section(&mut self, ui: &mut Ui) {
        if self.state.foreign_stages.is_empty() {
            return;
        }
        let mut toggle_include: Option<(String, bool)> = None;
        let mut toggle_park: Option<(String, bool)> = None;
        let can_mutate = !self.state.game_running && self.worker_rx.is_none();

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("OTHER STAGES DETECTED IN ~MODS")
                    .font(font_extrabold(12.0))
                    .color(TEXT_MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} PACK{}  \u{2022}  NON-DESTRUCTIVE CO-MANAGEMENT",
                        self.state.foreign_stages.len(),
                        if self.state.foreign_stages.len() == 1 {
                            ""
                        } else {
                            "S"
                        }
                    ))
                    .font(font_mono(10.5))
                    .color(TEXT_MUTED),
                );
            });
        });
        ui.add_space(6.0);

        for fp in &self.state.foreign_stages {
            let (strip_col, border_col) = if fp.is_parked {
                (TEXT_MUTED, BORDER_SUBTLE)
            } else if fp.included_in_merge {
                (OK_FG, OK_BORDER)
            } else if fp.has_menu_tables {
                (AMBER_FG, AMBER_BORDER)
            } else {
                (INFO_FG, BORDER_SUBTLE)
            };

            let card_resp = Frame::new()
                .fill(SURFACE_CARD)
                .stroke(Stroke::new(1.0_f32, border_col))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin {
                    left: 16,
                    right: 12,
                    top: 10,
                    bottom: 10,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&fp.display_name)
                                        .font(font_extrabold(13.5))
                                        .color(if fp.is_parked {
                                            TEXT_MUTED
                                        } else {
                                            TEXT_PRIMARY
                                        }),
                                );
                                if fp.is_parked {
                                    render_pill(
                                        ui,
                                        "PARKED (.rsm-off)",
                                        SURFACE_INSET,
                                        TEXT_MUTED,
                                        BORDER_SUBTLE,
                                    );
                                } else if fp.included_in_merge {
                                    render_pill(
                                        ui,
                                        "MERGED INTO REGISTRY",
                                        OK_BG,
                                        OK_FG,
                                        OK_BORDER,
                                    );
                                } else if fp.has_menu_tables {
                                    render_pill(
                                        ui,
                                        "ACTIVE REGISTRY",
                                        AMBER_BG,
                                        AMBER_FG,
                                        AMBER_BORDER,
                                    );
                                }
                                if !fp.is_parked && fp.requires_priority_3 {
                                    render_pill(
                                        ui,
                                        "PRIORITY _3_P",
                                        INFO_BG,
                                        INFO_FG,
                                        INFO_BORDER,
                                    );
                                }
                            });

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                if !fp.is_parked && fp.has_menu_tables {
                                    let mut checked = fp.included_in_merge;
                                    let cb = ui.add_enabled(
                                        can_mutate,
                                        egui::Checkbox::new(
                                            &mut checked,
                                            RichText::new("Include in Merged Registry")
                                                .font(font_regular(12.0))
                                                .color(TEXT_SECONDARY),
                                        ),
                                    );
                                    if cb.changed() {
                                        toggle_include = Some((fp.stem.clone(), checked));
                                    }
                                    ui.add_space(8.0);
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "{} file(s){}",
                                        fp.file_count,
                                        if fp.is_parked {
                                            "  \u{2022}  Ignored by ACR (files preserved)"
                                        } else {
                                            ""
                                        }
                                    ))
                                    .font(font_mono(11.0))
                                    .color(TEXT_MUTED),
                                );
                            });
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if fp.is_parked {
                                if compact_button(ui, "ENABLE", 28.0, can_mutate).clicked() {
                                    toggle_park = Some((fp.stem.clone(), false));
                                }
                            } else if compact_button(ui, "PARK (.rsm-off)", 28.0, can_mutate)
                                .clicked()
                            {
                                toggle_park = Some((fp.stem.clone(), true));
                            }
                        });
                    });
                });

            let c_rect = card_resp.response.rect;
            let strip = Rect::from_min_max(
                Pos2::new(c_rect.min.x, c_rect.min.y + 4.0),
                Pos2::new(c_rect.min.x + 3.0, c_rect.max.y - 4.0),
            );
            ui.painter().rect_filled(strip, 1.5, strip_col);
            ui.add_space(6.0);
        }

        if let Some((stem, inc)) = toggle_include {
            self.set_foreign_included(&stem, inc);
        } else if let Some((stem, park)) = toggle_park {
            self.toggle_foreign_parked(&stem, park);
        }
    }

    fn render_stage_list(&mut self, ui: &mut Ui) {
        let mut to_remove: Option<String> = None;
        let mut open_legacy_backup = false;
        let mut open_sheet_modal: Option<(String, String, String, Vec<u8>)> = None;
        let query = self.state.filter_query.trim().to_ascii_lowercase();

        let mut groups: BTreeMap<String, Vec<StageRowView>> = BTreeMap::new();
        for st in &self.state.stages {
            if !query.is_empty()
                && !st.stage_name.to_ascii_lowercase().contains(&query)
                && !st.rally_name.to_ascii_lowercase().contains(&query)
            {
                continue;
            }
            groups
                .entry(st.rally_name.clone())
                .or_default()
                .push(st.clone());
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("INSTALLED STAGES")
                    .font(font_black(19.0))
                    .color(TEXT_PRIMARY),
            );
            if self.state.stages.len() >= 5 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.state.filter_query)
                            .hint_text("Filter stages or rallies...")
                            .desired_width(210.0),
                    );
                });
            }
        });
        ui.add_space(12.0);

        // Top Update Available Banner when >= 1 installed stage has an available update
        if !self.state.update_banner_dismissed {
            let updatable_names: Vec<String> = self
                .state
                .stages
                .iter()
                .filter(|s| !s.is_legacy && s.update_available_build.is_some())
                .map(|s| s.stage_name.clone())
                .collect();
            if !updatable_names.is_empty() {
                let count = updatable_names.len();
                let names_joined = updatable_names.join(", ");
                let headline = if count == 1 {
                    "STAGE UPDATE AVAILABLE"
                } else {
                    "STAGE UPDATES AVAILABLE"
                };
                let body = format!(
                    "Update available for {count} stage{}: {names_joined}",
                    if count == 1 { "" } else { "s" }
                );
                let mut open_stages = false;
                let mut dismiss = false;
                let frame_resp = Frame::new()
                    .fill(GOLD_SUBTLE_BG)
                    .stroke(Stroke::new(1.0_f32, GOLD_BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin {
                        left: 16,
                        right: 12,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        let total_w = ui.available_width();
                        let reserve_w = 248.0;
                        let text_w = (total_w - reserve_w).max(200.0);
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(text_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                                    ui.set_max_width(text_w);
                                    ui.label(
                                        RichText::new(headline)
                                            .font(font_black(12.5))
                                            .color(GOLD),
                                    );
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(&body)
                                            .font(font_regular(12.5))
                                            .color(TEXT_PRIMARY),
                                    );
                                },
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if compact_button(ui, "\u{00d7}", 28.0, true).clicked() {
                                    dismiss = true;
                                }
                                ui.add_space(6.0);
                                if primary_button(
                                    ui,
                                    "OPEN COMMUNITY STAGES >",
                                    32.0,
                                    true,
                                )
                                .clicked()
                                {
                                    open_stages = true;
                                }
                            });
                        });
                    });
                let b_rect = frame_resp.response.rect;
                let left_bar = Rect::from_min_max(
                    Pos2::new(b_rect.min.x, b_rect.min.y + 3.0),
                    Pos2::new(b_rect.min.x + 3.0, b_rect.max.y - 3.0),
                );
                ui.painter().rect_filled(left_bar, 1.5, GOLD);
                if open_stages && !self.headless_mode {
                    open_https_url(COMMUNITY_STAGES_URL);
                }
                if dismiss {
                    self.state.update_banner_dismissed = true;
                }
                ui.add_space(12.0);
            }
        }

        let can_mutate = !self.state.game_running
            && self.state.mod_conflict.is_none()
            && self.state.unsupported_game.is_none();

        for (rally_name, mut rows) in groups {
                rows.sort_by(|a, b| {
                    (
                        a.stage_order.unwrap_or(u32::MAX),
                        a.stage_name.to_ascii_lowercase(),
                        a.stage_id.as_str(),
                    )
                        .cmp(&(
                            b.stage_order.unwrap_or(u32::MAX),
                            b.stage_name.to_ascii_lowercase(),
                            b.stage_id.as_str(),
                        ))
                });
                let total_bytes: u64 = rows.iter().map(|r| r.size_bytes).sum();
                let stage_word = if rows.len() == 1 { "STAGE" } else { "STAGES" };

                // Group header: the size readout on the right is laid out FIRST and never wraps or
                // clips; the rally name takes what is left and ends in an ellipsis if too long.
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "{} {}  \u{2022}  {}",
                                    rows.len(),
                                    stage_word,
                                    format_gb(total_bytes)
                                ))
                                .font(font_mono(11.0))
                                .color(TEXT_MUTED),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                        ui.add_space(12.0);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(rally_name.to_ascii_uppercase())
                                        .font(font_extrabold(12.0))
                                        .color(TEXT_MUTED),
                                )
                                .truncate(),
                            );
                        });
                    });
                });
                ui.add_space(6.0);

                for st in rows {
                    let (surf_bg, surf_fg, surf_border) = surface_colors(st.surface.as_deref());
                    let card_resp = Frame::new()
                        .fill(SURFACE_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin {
                            left: 16,
                            right: 14,
                            top: 11,
                            bottom: 11,
                        })
                        .show(ui, |ui| {
                            let card_inner_w = ui.available_width();
                            ui.set_width(card_inner_w);
                            // Two columns: an info column that shrinks with the window (title, badges,
                            // by-line, notes) and a fixed action column on the right for REMOVE /
                            // BACKUP LEGACY, so a long title or many badges can never cover the button
                            // or push the card wider than the list.
                            let action_col_w = if st.is_legacy {
                                STAGE_CARD_LEGACY_ACTION_W
                            } else {
                                STAGE_CARD_ACTION_W
                            };
                            let info_w = (card_inner_w - action_col_w - STAGE_CARD_COL_GAP)
                                .max(STAGE_CARD_MIN_INFO_W);
                            ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(info_w, 0.0),
                                Layout::top_down(Align::Min),
                                |ui| {
                            ui.set_width(info_w);
                            // Row 1: stage name on its own line; wraps inside the info column.
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&st.stage_name)
                                        .font(font_extrabold(15.0))
                                        .color(TEXT_PRIMARY),
                                )
                                .wrap(),
                            );

                            // Row 2: all badges in one row that wraps as whole badges.
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                if let Some(surf) = &st.surface {
                                    render_pill(ui, surf, surf_bg, surf_fg, surf_border);
                                }
                                if let Some(km) = st.length_km {
                                    render_pill(
                                        ui,
                                        &format!("{km:.1} KM"),
                                        SURFACE_INSET,
                                        TEXT_SECONDARY,
                                        BORDER_SUBTLE,
                                    );
                                }
                                if !st.is_legacy {
                                    if st.pack_kind == PackKind::Recipe {
                                        render_pill(
                                            ui,
                                            "RECIPE",
                                            INFO_BG,
                                            INFO_FG,
                                            INFO_BORDER,
                                        );
                                    }
                                    let ver_pill = match st
                                        .display_label
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                    {
                                        Some(l) if l.starts_with('v') || l.starts_with('V') => {
                                            format!("{l} \u{00b7} {}", st.build_number)
                                        }
                                        Some(l) => format!("v{l} \u{00b7} {}", st.build_number),
                                        None => st.build_number.clone(),
                                    };
                                    render_pill(
                                        ui,
                                        &ver_pill,
                                        GOLD_SUBTLE_BG,
                                        GOLD,
                                        GOLD_BORDER,
                                    );
                                    self.render_security_pill(ui, &st.signature_status);
                                    if let Some(ta) = &st.terrain_accuracy {
                                        self.render_terrain_accuracy_pill(ui, ta);
                                    }
                                    if st.channel == StageChannel::Draft {
                                        render_pill(
                                            ui,
                                            "DRAFT \u{00b7} DEV TEST",
                                            AMBER_BG,
                                            AMBER_FG,
                                            AMBER_BORDER,
                                        );
                                    } else if st.signature_status.is_verified()
                                        && st.menu_art_approved_by.is_some()
                                    {
                                        render_pill(
                                            ui,
                                            "ART APPROVED",
                                            OK_BG,
                                            OK_FG,
                                            OK_BORDER,
                                        );
                                    }
                                    if let Some(next_b) = &st.update_available_build {
                                        let target_url = st
                                            .update_page_url
                                            .clone()
                                            .unwrap_or_else(|| {
                                                format!("{COMMUNITY_STAGES_URL}#{}", st.stage_id)
                                            });
                                        let upd_resp = render_clickable_pill(
                                            ui,
                                            &format!("UPDATE: {next_b} >"),
                                            GOLD_SUBTLE_BG,
                                            GOLD,
                                            GOLD_BORDER,
                                        )
                                        .on_hover_text(format!(
                                            "Open stage download page: {target_url}"
                                        ));
                                        if upd_resp.clicked() && !self.headless_mode {
                                            open_https_url(&target_url);
                                        }
                                    }
                                } else {
                                    render_pill(
                                        ui,
                                        "LEGACY",
                                        AMBER_BG,
                                        AMBER_FG,
                                        AMBER_BORDER,
                                    );
                                }
                            });

                            ui.add_space(5.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("By {}", st.maker_name))
                                        .font(font_regular(12.5))
                                        .color(TEXT_SECONDARY),
                                );
                                if let Some(url) = &st.maker_url {
                                    ui.label(
                                        RichText::new("\u{2022}")
                                            .font(font_regular(12.5))
                                            .color(TEXT_MUTED),
                                    );
                                    let short_url =
                                        url.strip_prefix("https://").unwrap_or(url);
                                    let link = ui.add(
                                        egui::Button::new(
                                            RichText::new(short_url)
                                                .font(font_mono(11.5))
                                                .color(GOLD)
                                                .underline(),
                                        )
                                        .frame(false),
                                    );
                                    if link.clicked() && !self.headless_mode {
                                        open_https_url(url);
                                    }
                                }
                                ui.label(
                                    RichText::new(format!(
                                        "\u{2022}  {}  \u{2022}  {}  \u{2022}  {}",
                                        st.build_number,
                                        st.short_build_id,
                                        format_gb(st.size_bytes)
                                    ))
                                    .font(font_mono(11.5))
                                    .color(TEXT_MUTED),
                                );
                            });

                            if let Some(ta) = &st.terrain_accuracy {
                                if ta.is_low_accuracy() {
                                    if let Some(warning) = ta.display_warning() {
                                        ui.add_space(4.0);
                                        let warn_col = if ta.is_grade_c() {
                                            ALERT_FG
                                        } else {
                                            AMBER_FG
                                        };
                                        ui.label(
                                            RichText::new(warning)
                                                .font(font_regular(11.5))
                                                .color(warn_col),
                                        );
                                    }
                                }
                            }

                            if !st.is_legacy && st.channel == StageChannel::Draft {
                                ui.add_space(3.0);
                                ui.label(
                                    RichText::new(
                                        "Local test build \u{2014} menu art not approved for public release",
                                    )
                                    .font(font_regular(11.5))
                                    .color(AMBER_FG),
                                );
                            } else if !st.is_legacy {
                                if let Some(by) = &st.menu_art_approved_by {
                                    ui.add_space(3.0);
                                    let date_part = st
                                        .menu_art_approved_date
                                        .as_deref()
                                        .map(|d| format!(" \u{00b7} {d}"))
                                        .unwrap_or_default();
                                    let approval_line =
                                        format!("Approved by {by}{date_part}");
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(
                                            RichText::new(&approval_line)
                                                .font(font_mono(11.0))
                                                .color(OK_FG),
                                        );
                                        if let Some(jpg) = &st.contact_sheet_jpeg {
                                            ui.label(
                                                RichText::new("\u{2022}")
                                                    .font(font_mono(11.0))
                                                    .color(TEXT_MUTED),
                                            );
                                            let view_btn = ui.add(
                                                egui::Button::new(
                                                    RichText::new("VIEW CONTACT SHEET")
                                                        .font(font_mono_bold(10.5))
                                                        .color(GOLD)
                                                        .underline(),
                                                )
                                                .frame(false),
                                            );
                                            if view_btn.clicked() && !self.headless_mode {
                                                open_sheet_modal = Some((
                                                    format!("stage_{}", st.stage_id),
                                                    format!(
                                                        "{} \u{2014} {}",
                                                        st.rally_name, st.stage_name
                                                    ),
                                                    approval_line.clone(),
                                                    jpg.clone(),
                                                ));
                                            }
                                        }
                                    });
                                }
                            }

                            if let Some(sum) = &st.summary {
                                if self.state.selected_stage_id.as_deref()
                                    == Some(st.stage_id.as_str())
                                    || st.is_legacy
                                {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(sum)
                                            .font(font_regular(12.5))
                                            .color(TEXT_SECONDARY),
                                    );
                                }
                            }
                                },
                            );

                            // Fixed action column (top-right), never overlapped by the info column.
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width().max(action_col_w), 0.0),
                                Layout::top_down(Align::Max),
                                |ui| {
                                    if st.is_legacy {
                                        let bak = compact_button(
                                            ui,
                                            "BACKUP LEGACY",
                                            30.0,
                                            !self.state.game_running,
                                        );
                                        if bak.clicked() {
                                            open_legacy_backup = true;
                                        }
                                    } else {
                                        let rem = secondary_button(ui, "REMOVE", 30.0, can_mutate);
                                        rem.widget_info(|| {
                                            egui::WidgetInfo::labeled(
                                                egui::WidgetType::Button,
                                                can_mutate,
                                                format!("Remove {}", st.stage_name),
                                            )
                                        });
                                        if rem.clicked() {
                                            to_remove = Some(st.stage_id.clone());
                                        }
                                    }
                                },
                            );
                            });
                        });

                    // Crisp 3px surface-colored left accent strip
                    let c_rect = card_resp.response.rect;
                    let strip_color = if st.is_legacy { AMBER_FG } else { surf_fg };
                    let strip = Rect::from_min_max(
                        Pos2::new(c_rect.min.x, c_rect.min.y + 4.0),
                        Pos2::new(c_rect.min.x + 3.0, c_rect.max.y - 4.0),
                    );
                    ui.painter().rect_filled(strip, 1.5, strip_color);

                    ui.add_space(8.0);
                }
                ui.add_space(10.0);
            }

            self.render_foreign_stages_section(ui);

            ui.add_space(4.0);
            ui.label(
                RichText::new("Drop another .rsmstage file anywhere in this window to add or update.")
                    .font(font_regular(12.5))
                    .color(TEXT_MUTED),
            );

        if let Some(modal) = open_sheet_modal {
            self.contact_sheet_modal = Some(modal);
        } else if let Some(id) = to_remove {
            self.open_remove_preview(&id);
        } else if open_legacy_backup {
            self.open_legacy_conflict_screen(None, None);
        }
    }

    fn render_legacy_conflict(&mut self, ui: &mut Ui, lc: LegacyConflictView) {
        let card_resp = Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(22))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                render_pill(
                    ui,
                    "LEGACY MOD DETECTED",
                    AMBER_BG,
                    AMBER_FG,
                    AMBER_BORDER,
                );
                ui.add_space(10.0);

                ui.label(
                    RichText::new("Legacy Mod Detected in ~mods")
                        .font(font_black(21.0))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(8.0);

                let intro = if let Some(stage_name) = &lc.pending_stage_name {
                    format!(
                        "Your .rsmstage pack ({stage_name}) is valid and ready to install. However, an older single-stage registry pack is still present in ~mods and would override RSM Stage Manager's multi-stage menu."
                    )
                } else {
                    "An older single-stage registry pack is currently installed in ~mods. Moving it out of ~mods allows RSM Stage Manager to build a clean multi-stage menu registry."
                        .to_string()
                };
                ui.label(
                    RichText::new(intro)
                        .font(font_regular(13.5))
                        .color(TEXT_SECONDARY),
                );

                ui.add_space(14.0);
                ui.label(
                    RichText::new("CONFLICTING LEGACY FILES")
                        .font(font_extrabold(11.0))
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);

                Frame::new()
                    .fill(SURFACE_INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if lc.legacy_files.is_empty() {
                            ui.label(
                                RichText::new("~mods\\zz_aveyron_registry_P.*")
                                    .font(font_mono(12.0))
                                    .color(AMBER_FG),
                            );
                        } else {
                            for f in &lc.legacy_files {
                                ui.horizontal(|ui| {
                                    render_pill(
                                        ui,
                                        "BACKUP",
                                        AMBER_BG,
                                        AMBER_FG,
                                        AMBER_BORDER,
                                    );
                                    ui.add_space(6.0);
                                    ui.label(
                                        RichText::new(format!("~mods\\{f}"))
                                            .font(font_mono(12.0))
                                            .color(TEXT_PRIMARY),
                                    );
                                });
                                ui.add_space(3.0);
                            }
                        }
                    });

                ui.add_space(12.0);
                ui.label(
                    RichText::new(
                        "Files will be moved safely to ~mods\\_legacy_backup\\ (renamed with .bak so Assetto Corsa Rally will not load them). Nothing is permanently deleted.",
                    )
                    .font(font_regular(12.5))
                    .color(TEXT_MUTED),
                );

                ui.add_space(18.0);
                let btn_label = if lc.pending_pack.is_some() {
                    "BACKUP LEGACY FILES & CONTINUE"
                } else {
                    "BACKUP LEGACY FILES"
                };
                ui.horizontal(|ui| {
                    if primary_button(ui, btn_label, 40.0, !self.state.game_running).clicked()
                        && !self.headless_mode
                    {
                        self.execute_backup_legacy(lc.pending_pack.clone());
                        return;
                    }
                    ui.add_space(8.0);
                    if secondary_button(ui, "OPEN ~MODS FOLDER", 38.0, true).clicked()
                        && !self.headless_mode
                    {
                        open_folder(&lc.mods_dir);
                    }
                    ui.add_space(8.0);
                    if secondary_button(ui, "CANCEL", 38.0, true).clicked() {
                        self.pending_pack_queue.clear();
                        self.state.screen = ScreenState::StageList;
                    }
                });
            });

        let c_rect = card_resp.response.rect;
        let top_bar = Rect::from_min_max(
            Pos2::new(c_rect.min.x + 1.0, c_rect.min.y),
            Pos2::new(c_rect.max.x - 1.0, c_rect.min.y + 3.0),
        );
        ui.painter().rect_filled(top_bar, 1.5, AMBER_FG);
    }

    fn render_action_preview(&mut self, ui: &mut Ui, preview: ActionPreviewView) {
        self.draw_section_header(ui, &preview.headline);
        ui.add_space(10.0);

        // Pre-load embedded contact sheet thumbnail texture if present
        let sheet_tex = preview.contact_sheet_jpeg.as_ref().and_then(|jpg| {
            let key = format!("preview_{}_{}", preview.target_stage_id, preview.short_build_id);
            self.get_or_load_contact_sheet_texture(ui.ctx(), &key, jpg)
        });
        let mut open_sheet_modal: Option<(String, String, String, Vec<u8>)> = None;

        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "{}  \u{2014}  {}",
                            preview.rally_name, preview.stage_name
                        ))
                        .font(font_extrabold(16.5))
                        .color(TEXT_PRIMARY),
                    );
                    if let Some(surf) = &preview.surface {
                        let (bg, fg, border) = surface_colors(Some(surf));
                        render_pill(ui, surf, bg, fg, border);
                    }
                    if let Some(km) = preview.length_km {
                        render_pill(
                            ui,
                            &format!("{km:.1} KM"),
                            SURFACE_INSET,
                            TEXT_SECONDARY,
                            BORDER_SUBTLE,
                        );
                    }
                    if preview.pack_kind == PackKind::Recipe {
                        render_pill(
                            ui,
                            "CLEAN-ROOM RECIPE",
                            INFO_BG,
                            INFO_FG,
                            INFO_BORDER,
                        );
                    }
                    if let Some(ta) = &preview.terrain_accuracy {
                        self.render_terrain_accuracy_pill(ui, ta);
                    }
                    if preview.channel == StageChannel::Draft {
                        render_pill(
                            ui,
                            "DRAFT \u{00b7} DEV TEST",
                            AMBER_BG,
                            AMBER_FG,
                            AMBER_BORDER,
                        );
                    } else if preview.signature_status.is_verified()
                        && preview.menu_art_approved_by.is_some()
                    {
                        render_pill(ui, "ART APPROVED", OK_BG, OK_FG, OK_BORDER);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(format!("Maker: {}", preview.maker_name))
                            .font(font_regular(13.0))
                            .color(TEXT_SECONDARY),
                    );
                    if let Some(url) = &preview.maker_url {
                        ui.label(RichText::new("\u{2022}").color(TEXT_MUTED));
                        let short = url.strip_prefix("https://").unwrap_or(url);
                        ui.label(RichText::new(short).font(font_mono(11.5)).color(GOLD));
                    }
                });
                ui.add_space(4.0);

                let ver_line = if preview.operation == OperationKind::Remove {
                    format!(
                        "INSTALLED: {}  \u{2022}  ID {}",
                        preview
                            .current_version
                            .as_deref()
                            .unwrap_or(&preview.incoming_version),
                        preview.short_build_id
                    )
                } else if let Some(cur) = &preview.current_version {
                    format!(
                        "INSTALLED: {} -> NEW: {}  \u{2022}  ID {}",
                        cur, preview.incoming_version, preview.short_build_id
                    )
                } else {
                    format!(
                        "VERSION: {}  \u{2022}  ID {}",
                        preview.incoming_version, preview.short_build_id
                    )
                };
                ui.label(RichText::new(ver_line).font(font_mono(12.0)).color(TEXT_MUTED));

                // Prominent upgrade / downgrade / reinstall version callout
                match preview.version_change {
                    VersionChangeKind::Upgrade => {
                        ui.add_space(8.0);
                        let old_s = preview
                            .old_version_short
                            .as_deref()
                            .or(preview.current_version.as_deref())
                            .unwrap_or("installed");
                        Frame::new()
                            .fill(OK_BG)
                            .stroke(Stroke::new(1.0_f32, OK_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(format!(
                                        "INSTALLED: {} -> NEW: {}",
                                        old_s, preview.new_version_short
                                    ))
                                    .font(font_mono_bold(12.0))
                                    .color(OK_FG),
                                );
                            });
                    }
                    VersionChangeKind::Downgrade => {
                        ui.add_space(8.0);
                        let old_s = preview
                            .old_version_short
                            .as_deref()
                            .or(preview.current_version.as_deref())
                            .unwrap_or("installed");
                        Frame::new()
                            .fill(AMBER_BG)
                            .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(format!(
                                        "DOWNGRADE WARNING \u{2014} INSTALLED: {} -> NEW: {} (older build than currently installed)",
                                        old_s, preview.new_version_short
                                    ))
                                    .font(font_mono_bold(12.0))
                                    .color(AMBER_FG),
                                );
                            });
                    }
                    VersionChangeKind::ReinstallSame => {
                        ui.add_space(8.0);
                        let old_s = preview
                            .old_version_short
                            .as_deref()
                            .or(preview.current_version.as_deref())
                            .unwrap_or(&preview.new_version_short);
                        Frame::new()
                            .fill(SURFACE_INSET)
                            .stroke(Stroke::new(1.0_f32, BORDER_STRONG))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(format!(
                                        "REINSTALLING SAME VERSION \u{2014} INSTALLED: {} -> NEW: {}",
                                        old_s, preview.new_version_short
                                    ))
                                    .font(font_mono_bold(11.5))
                                    .color(TEXT_SECONDARY),
                                );
                            });
                    }
                    VersionChangeKind::NewInstall | VersionChangeKind::Remove => {}
                }

                // Layer 1 (.pak/.utoc/.ucas sandbox) + Layer 2 (Ed25519 / TrustCatalog) security trust bar
                if preview.operation != OperationKind::Remove {
                    ui.add_space(8.0);
                    let (sec_bg, sec_border, sec_fg, sec_badge, sec_detail) =
                        match &preview.signature_status {
                            SignatureStatus::OfficialVerified {
                                signer,
                                key_fingerprint,
                            } => (
                                OK_BG,
                                OK_BORDER,
                                OK_FG,
                                "VERIFIED \u{00b7} OFFICIAL",
                                format!(
                                    "Ed25519 signed by {signer} (key {key_fingerprint}) \u{2022} Sandbox checked ({} packages).",
                                    preview.utoc_files_checked
                                ),
                            ),
                            SignatureStatus::CatalogVerified {
                                maker,
                                catalog_updated_utc,
                                ..
                            } => (
                                OK_BG,
                                OK_BORDER,
                                OK_FG,
                                "VERIFIED \u{00b7} CATALOG",
                                format!(
                                    "SHA-256 matched official TrustCatalog ({catalog_updated_utc}, maker: {maker}) \u{2022} Sandbox checked ({} packages).",
                                    preview.utoc_files_checked
                                ),
                            ),
                            SignatureStatus::CommunitySigned {
                                key_fingerprint, ..
                            } => (
                                AMBER_BG,
                                AMBER_BORDER,
                                AMBER_FG,
                                "UNVERIFIED \u{00b7} UNTRUSTED KEY",
                                format!(
                                    "SANDBOX CHECKED (.pak/.utoc/.ucas, {} packages) \u{00b7} UNVERIFIED SOURCE (signed by unrecognized key {key_fingerprint}).",
                                    preview.utoc_files_checked
                                ),
                            ),
                            SignatureStatus::Unsigned => (
                                AMBER_BG,
                                AMBER_BORDER,
                                AMBER_FG,
                                "UNVERIFIED \u{00b7} EXTERNAL SOURCE",
                                format!(
                                    "SANDBOX CHECKED (.pak/.utoc/.ucas, {} packages) \u{00b7} UNVERIFIED SOURCE (no official signature or catalog entry).",
                                    preview.utoc_files_checked
                                ),
                            ),
                        };
                    Frame::new()
                        .fill(sec_bg)
                        .stroke(Stroke::new(1.0_f32, sec_border))
                        .corner_radius(CornerRadius::same(5))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                render_pill(ui, sec_badge, sec_bg, sec_fg, sec_border);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(sec_detail)
                                        .font(font_regular(11.5))
                                        .color(TEXT_SECONDARY),
                                );
                            });
                        });

                    // Warning-gated confirmation for unverified external packs
                    if !preview.signature_status.is_verified() {
                        if preview.overwriting_verified_stage {
                            ui.add_space(8.0);
                            Frame::new()
                                .fill(ALERT_BG)
                                .stroke(Stroke::new(1.5_f32, ALERT_BORDER))
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(
                                            "WARNING: OVERWRITING A VERIFIED STAGE WITH AN UNVERIFIED PACK",
                                        )
                                        .font(font_mono_bold(11.5))
                                        .color(ALERT_FG),
                                    );
                                    ui.add_space(3.0);
                                    ui.label(
                                        RichText::new(
                                            "The currently installed version of this stage is VERIFIED. Proceeding will replace it with an unverified external archive.",
                                        )
                                        .font(font_regular(11.5))
                                        .color(TEXT_PRIMARY),
                                    );
                                });
                        }

                        ui.add_space(8.0);
                        let mut ack = preview.unverified_risk_acknowledged;
                        Frame::new()
                            .fill(AMBER_BG)
                            .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new("UNVERIFIED EXTERNAL STAGE \u{2014} REVIEW BEFORE INSTALLING")
                                        .font(font_mono_bold(11.0))
                                        .color(AMBER_FG),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Automated .pak/.utoc/.ucas sandbox checks passed, but this pack is not signed by Rally Studio Maker and is not in the official TrustCatalog. Only install stages from sources you trust.",
                                    )
                                    .font(font_regular(11.5))
                                    .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                let cb = ui.checkbox(
                                    &mut ack,
                                    RichText::new(
                                        "I understand this stage is not verified by the Rally Studio Maker catalog and install it at my own risk",
                                    )
                                    .font(font_regular(12.0))
                                    .color(PURE_WHITE),
                                );
                                if cb.changed() {
                                    if let ScreenState::ActionPreview(ref mut cur) = self.state.screen {
                                        cur.unverified_risk_acknowledged = ack;
                                    }
                                }
                            });
                    }

                    // Low-Accuracy Terrain callout when DTM/DEM has no LiDAR (Grade B amber / Grade C red)
                    if let Some(ta) = &preview.terrain_accuracy {
                        if ta.is_low_accuracy() {
                            ui.add_space(8.0);
                            let (bg, border, fg) = if ta.is_grade_c() {
                                (ALERT_BG, ALERT_BORDER, ALERT_FG)
                            } else {
                                (AMBER_BG, AMBER_BORDER, AMBER_FG)
                            };
                            Frame::new()
                                .fill(bg)
                                .stroke(Stroke::new(1.0_f32, border))
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(10, 7))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(
                                        RichText::new(ta.display_badge())
                                            .font(font_mono_bold(11.0))
                                            .color(fg),
                                    );
                                    if let Some(warning) = ta.display_warning() {
                                        ui.add_space(3.0);
                                        ui.label(
                                            RichText::new(warning)
                                                .font(font_regular(11.5))
                                                .color(TEXT_PRIMARY),
                                        );
                                    }
                                });
                        }
                    }

                    // Clean-room recipe pack guidance when required local tools (`retoc`/`usmap`) are missing
                    if let Some(guidance) = &preview.recipe_tools_guidance {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(AMBER_BG)
                            .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.label(
                                    RichText::new(
                                        "LOCAL TOOLS REQUIRED FOR CLEAN-ROOM RECIPE PACK",
                                    )
                                    .font(font_mono_bold(11.0))
                                    .color(AMBER_FG),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(guidance)
                                        .font(font_regular(11.5))
                                        .color(TEXT_PRIMARY),
                                );
                                ui.add_space(6.0);
                                if compact_button(ui, "OPEN TOOLS FOLDER", 26.0, true).clicked()
                                    && !self.headless_mode
                                {
                                    let tools_dir = app_data_dir().join("tools");
                                    let _ = std::fs::create_dir_all(&tools_dir);
                                    open_folder(&tools_dir);
                                }
                            });
                    }

                    // Channel & Menu Art Contact Sheet Approval status
                    if preview.pack_kind == PackKind::Recipe {
                        render_pill(
                            ui,
                            "CLEAN-ROOM RECIPE",
                            INFO_BG,
                            INFO_FG,
                            INFO_BORDER,
                        );
                    }
                    if let Some(ta) = &preview.terrain_accuracy {
                        self.render_terrain_accuracy_pill(ui, ta);
                    }
                    if preview.channel == StageChannel::Draft {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(AMBER_BG)
                            .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 7))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal_wrapped(|ui| {
                                    render_pill(
                                        ui,
                                        "DRAFT \u{00b7} DEV TEST",
                                        AMBER_BG,
                                        AMBER_FG,
                                        AMBER_BORDER,
                                    );
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(
                                            "Local test build \u{2014} menu art not approved for public release (installable locally into ACR).",
                                        )
                                        .font(font_regular(11.5))
                                        .color(AMBER_FG),
                                    );
                                });
                            });
                    } else if preview.signature_status.is_verified() {
                        if let Some(by) = &preview.menu_art_approved_by {
                        ui.add_space(8.0);
                        let date_part = preview
                            .menu_art_approved_date
                            .as_deref()
                            .map(|d| format!(" \u{00b7} {d}"))
                            .unwrap_or_default();
                        let approval_line = format!("Approved by {by}{date_part}");
                        Frame::new()
                            .fill(SURFACE_INSET)
                            .stroke(Stroke::new(1.0_f32, OK_BORDER))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            render_pill(
                                                ui,
                                                "ART APPROVED",
                                                OK_BG,
                                                OK_FG,
                                                OK_BORDER,
                                            );
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(&approval_line)
                                                    .font(font_mono(11.5))
                                                    .color(TEXT_PRIMARY),
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.label(
                                            RichText::new(
                                                "Embedded contact sheet SHA-256 verified against meta/menu_art_approval.json.",
                                            )
                                            .font(font_regular(11.0))
                                            .color(TEXT_MUTED),
                                        );
                                        if let Some(jpg) = &preview.contact_sheet_jpeg {
                                            ui.add_space(4.0);
                                            let open_btn = ui.add(
                                                egui::Button::new(
                                                    RichText::new("VIEW FULL CONTACT SHEET")
                                                        .font(font_mono_bold(10.5))
                                                        .color(GOLD)
                                                        .underline(),
                                                )
                                                .frame(false),
                                            );
                                            if open_btn.clicked() && !self.headless_mode {
                                                open_sheet_modal = Some((
                                                    format!(
                                                        "preview_{}_{}",
                                                        preview.target_stage_id,
                                                        preview.short_build_id
                                                    ),
                                                    format!(
                                                        "{} \u{2014} {}",
                                                        preview.rally_name, preview.stage_name
                                                    ),
                                                    approval_line.clone(),
                                                    jpg.clone(),
                                                ));
                                            }
                                        }
                                    });
                                    if let Some(tex) = &sheet_tex {
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                let sz = tex.size_vec2();
                                                let aspect = if sz.y > 0.0 {
                                                    (sz.x / sz.y).clamp(0.5, 2.5)
                                                } else {
                                                    16.0 / 9.0
                                                };
                                                let thumb_h = 68.0;
                                                let thumb_w = (thumb_h * aspect).min(148.0);
                                                let resp = ui.add(
                                                    egui::Image::new((
                                                        tex.id(),
                                                        Vec2::new(thumb_w, thumb_h),
                                                    ))
                                                    .corner_radius(CornerRadius::same(4))
                                                    .sense(Sense::click()),
                                                );
                                                if resp.clicked() && !self.headless_mode {
                                                    if let Some(jpg) = &preview.contact_sheet_jpeg {
                                                        open_sheet_modal = Some((
                                                            format!(
                                                                "preview_{}_{}",
                                                                preview.target_stage_id,
                                                                preview.short_build_id
                                                            ),
                                                            format!(
                                                                "{} \u{2014} {}",
                                                                preview.rally_name,
                                                                preview.stage_name
                                                            ),
                                                            approval_line.clone(),
                                                            jpg.clone(),
                                                        ));
                                                    }
                                                }
                                            },
                                        );
                                    }
                                });
                            });
                        }
                    }
                }

                ui.add_space(14.0);
                ui.label(
                    RichText::new("FILES TO WRITE / MODIFY")
                        .font(font_extrabold(11.0))
                        .color(TEXT_MUTED),
                );
                ui.add_space(6.0);

                Frame::new()
                    .fill(SURFACE_INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for f in &preview.files {
                            ui.horizontal(|ui| {
                                let (abg, afg, aborder) = match f.action.as_str() {
                                    "DELETE" => (ALERT_BG, ALERT_FG, ALERT_BORDER),
                                    "REPLACE" | "REBUILD" => (AMBER_BG, AMBER_FG, AMBER_BORDER),
                                    _ => (INFO_BG, INFO_FG, INFO_BORDER),
                                };
                                render_pill(ui, &f.action, abg, afg, aborder);
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(&f.path)
                                        .font(font_mono(11.5))
                                        .color(TEXT_PRIMARY),
                                );
                                if f.size_bytes > 0 {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        ui.label(
                                            RichText::new(format_gb(f.size_bytes))
                                                .font(font_mono(11.5))
                                                .color(TEXT_MUTED),
                                        );
                                    });
                                }
                            });
                            ui.add_space(3.0);
                        }
                    });

                ui.add_space(12.0);
                let has_space = preview.available_bytes >= preview.required_bytes;
                if has_space {
                    let after = preview.available_bytes.saturating_sub(preview.required_bytes);
                    Frame::new()
                        .fill(SURFACE_INSET)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(12, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!(
                                    "DISK SPACE  \u{2022}  Required: {}  \u{2022}  Free on {}: {}  \u{2022}  After: {}",
                                    format_gb(preview.required_bytes),
                                    preview.drive_label,
                                    format_gb(preview.available_bytes),
                                    format_gb(after)
                                ))
                                .font(font_mono(11.5))
                                .color(TEXT_SECONDARY),
                            );
                        });
                } else {
                    let shortfall = preview.required_bytes.saturating_sub(preview.available_bytes);
                    Frame::new()
                        .fill(ALERT_BG)
                        .stroke(Stroke::new(1.0_f32, ALERT_BORDER))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(
                                RichText::new(format!(
                                    "NOT ENOUGH SPACE ON {} \u{2014} Need {}, only {} free. Free at least {} to continue.",
                                    preview.drive_label,
                                    format_gb(preview.required_bytes),
                                    format_gb(preview.available_bytes),
                                    format_gb(shortfall)
                                ))
                                .font(font_mono_bold(11.5))
                                .color(ALERT_FG),
                            );
                        });
                }

                ui.add_space(8.0);
                let footer_note = if preview.queue_remaining > 0 {
                    format!(
                        "Rebuilds zz_rsm_registry_P (11 DataTables) for all installed RSM stages. (+{} more pack(s) queued next)",
                        preview.queue_remaining
                    )
                } else {
                    "Rebuilds zz_rsm_registry_P (11 DataTables) for all installed RSM stages."
                        .to_string()
                };
                ui.label(
                    RichText::new(footer_note)
                        .font(font_regular(12.5))
                        .color(TEXT_MUTED),
                );
            });
        ui.add_space(6.0);
        if let Some(modal) = open_sheet_modal {
            self.contact_sheet_modal = Some(modal);
        }
    }

    /// Sticky bottom CTA bar for Action Preview — always pinned inside the visible viewport
    /// regardless of window height while stage details & contact sheet scroll smoothly above.
    fn render_action_preview_footer(&mut self, ui: &mut Ui, preview: ActionPreviewView) {
        // Subtle 1px top border separating scrollable body from sticky action bar
        let panel_rect = ui.max_rect();
        ui.painter().line_segment(
            [
                Pos2::new(panel_rect.min.x - 24.0, panel_rect.min.y - 10.0),
                Pos2::new(panel_rect.max.x + 24.0, panel_rect.min.y - 10.0),
            ],
            Stroke::new(1.0_f32, BORDER_STRONG),
        );

        let has_space = preview.available_bytes >= preview.required_bytes;
        let is_unverified_install = preview.operation != OperationKind::Remove
            && !preview.signature_status.is_verified();
        let risk_ok = !is_unverified_install || preview.unverified_risk_acknowledged;
        let tools_ok = preview.recipe_tools_guidance.is_none();
        let confirm_enabled = has_space && !self.state.game_running && risk_ok && tools_ok;

        ui.horizontal_centered(|ui| {
            let confirm = if is_unverified_install {
                let fill = if confirm_enabled {
                    AMBER_FG
                } else {
                    SURFACE_ELEVATED
                };
                let text_col = if confirm_enabled {
                    GOLD_DARK
                } else {
                    TEXT_MUTED
                };
                let btn = egui::Button::new(
                    RichText::new(&preview.confirm_label)
                        .font(font_extrabold(13.0))
                        .color(text_col),
                )
                .fill(fill)
                .stroke(Stroke::new(
                    1.0_f32,
                    if confirm_enabled {
                        AMBER_BORDER
                    } else {
                        BORDER_SUBTLE
                    },
                ))
                .corner_radius(CornerRadius::same(5))
                .min_size(Vec2::new(160.0, 40.0));
                ui.add_enabled(confirm_enabled, btn)
            } else {
                primary_button(ui, &preview.confirm_label, 40.0, confirm_enabled)
            };
            self.last_confirm_button_rect = Some(confirm.rect);
            if confirm.clicked() {
                self.execute_preview(preview.clone());
                return;
            }
            ui.add_space(8.0);
            if !has_space && secondary_button(ui, "RECHECK SPACE", 38.0, true).clicked() {
                self.refresh_from_disk();
                return;
            }
            if secondary_button(ui, "CANCEL", 38.0, true).clicked() {
                self.pending_pack_queue.clear();
                self.state.screen = ScreenState::StageList;
                return;
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if has_space {
                    ui.label(
                        RichText::new(format!(
                            "Req: {}  \u{00b7}  Free ({}): {}",
                            format_gb(preview.required_bytes),
                            preview.drive_label,
                            format_gb(preview.available_bytes)
                        ))
                        .font(font_mono(11.0))
                        .color(TEXT_MUTED),
                    );
                } else {
                    render_pill(
                        ui,
                        "INSUFFICIENT DISK SPACE",
                        ALERT_BG,
                        ALERT_FG,
                        ALERT_BORDER,
                    );
                }
            });
        });
    }

    fn render_progress(&mut self, ui: &mut Ui, prog: &ProgressView) {
        self.draw_section_header(ui, &prog.title);
        ui.add_space(14.0);

        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (i, step) in prog.step_labels.iter().enumerate() {
                    ui.horizontal(|ui| {
                        let (box_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                        if i < prog.step_index {
                            ui.painter().rect_filled(box_rect, 4.0, GOLD);
                            draw_tick(ui.painter(), box_rect.center(), 11.0, GOLD_DARK);
                        } else if i == prog.step_index {
                            ui.painter().rect_filled(box_rect, 4.0, GOLD_SUBTLE_BG);
                            ui.painter().rect_stroke(
                                box_rect,
                                4.0,
                                Stroke::new(1.5_f32, GOLD),
                                StrokeKind::Inside,
                            );
                        } else {
                            ui.painter().rect_stroke(
                                box_rect,
                                4.0,
                                Stroke::new(1.0_f32, BORDER_STRONG),
                                StrokeKind::Inside,
                            );
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(step)
                                .font(if i <= prog.step_index {
                                    font_extrabold(13.5)
                                } else {
                                    font_regular(13.5)
                                })
                                .color(if i <= prog.step_index {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_MUTED
                                }),
                        );
                    });
                    ui.add_space(8.0);
                }

                ui.add_space(12.0);
                let (track_rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 12.0), Sense::hover());
                ui.painter().rect_filled(track_rect, 6.0, SURFACE_INSET);
                let fill_w = (track_rect.width() * prog.fraction.clamp(0.0, 1.0)).max(0.0);
                let fill_rect =
                    Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_rect.height()));
                ui.painter().rect_filled(fill_rect, 6.0, GOLD);

                ui.add_space(10.0);
                ui.label(
                    RichText::new(&prog.detail_mono)
                        .font(font_mono_bold(13.0))
                        .color(TEXT_PRIMARY),
                );

                if prog.can_cancel {
                    ui.add_space(16.0);
                    let _ = secondary_button(ui, "CANCEL", 36.0, true);
                }
            });
    }

    /// Drop zone drawn over the main column while files hover the window.
    fn render_drop_overlay(&self, ctx: &egui::Context, rect: Rect) {
        let files = &self.state.drop_hover_files;
        let n_packs = files
            .iter()
            .filter(|f| f.to_ascii_lowercase().ends_with(".rsmstage"))
            .count();
        let unknown_names = files.iter().all(|f| f.is_empty());
        let ok = n_packs > 0 || unknown_names;
        let t = ctx.input(|i| i.time) as f32;
        let appear = ctx.animate_bool_with_time(egui::Id::new("rsm_drop_overlay"), true, 0.12);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("rsm_drop_overlay_layer"),
        ));
        let alpha = (235.0 * appear) as u8;
        painter.rect_filled(
            rect,
            0.0,
            Color32::from_rgba_unmultiplied(0x10, 0x13, 0x19, alpha),
        );
        let zone = rect.shrink(18.0);
        let accent = if ok { GOLD } else { AMBER_FG };
        painter.rect_filled(zone, 10.0, if ok { GOLD_SUBTLE_BG } else { AMBER_BG });
        draw_dashed_rect(&painter, zone, Stroke::new(2.0_f32, accent), 10.0, 6.0);
        let c = zone.center();
        let bob = (t * 3.2).sin() * 3.0;
        draw_drop_arrow(&painter, Pos2::new(c.x, c.y - 58.0 + bob), 34.0, TEXT_PRIMARY, accent);
        let head = if !ok {
            "ONLY .RSMSTAGE STAGE PACKS CAN BE ADDED".to_string()
        } else if n_packs > 1 {
            format!("DROP TO OPEN {n_packs} STAGE PACKS")
        } else {
            "DROP TO OPEN THIS STAGE PACK".to_string()
        };
        painter.text(
            Pos2::new(c.x, c.y),
            egui::Align2::CENTER_CENTER,
            head,
            font_black(22.0),
            TEXT_PRIMARY,
        );
        let sub = if ok {
            let first = files
                .iter()
                .find(|f| f.to_ascii_lowercase().ends_with(".rsmstage"))
                .cloned()
                .unwrap_or_default();
            if first.is_empty() {
                "The card shows at once. The full safety check runs in the background.".to_string()
            } else {
                format!("{first}  \u{00b7}  card shows at once, safety check runs in the background")
            }
        } else {
            "This file is not a stage pack. Stage packs end in .rsmstage.".to_string()
        };
        painter.text(
            Pos2::new(c.x, c.y + 30.0),
            egui::Align2::CENTER_CENTER,
            sub,
            font_regular(13.5),
            TEXT_SECONDARY,
        );
    }

    fn render_opening_pack(&mut self, ui: &mut Ui, op: &OpeningPackView) {
        let ctx = ui.ctx().clone();
        let t = ctx.input(|i| i.time) as f32;
        let headline = match op.peek.as_ref().map(|p| p.version_change) {
            None => "OPENING STAGE PACK",
            Some(VersionChangeKind::NewInstall) => "INSTALL STAGE",
            Some(VersionChangeKind::Upgrade) => "UPDATE STAGE",
            Some(VersionChangeKind::ReinstallSame) => "REINSTALL STAGE",
            Some(VersionChangeKind::Downgrade) => "DOWNGRADE STAGE",
            Some(VersionChangeKind::Remove) => "OPENING STAGE PACK",
        };
        self.draw_section_header(ui, headline);
        ui.add_space(14.0);

        // Skeleton pulse: 1.4 s breathing between two dark greys (no spinner).
        let pulse = 0.5 + 0.5 * (t * std::f32::consts::TAU / 1.4).sin();
        let skel = SURFACE_ELEVATED.lerp_to_gamma(BORDER_SUBTLE, pulse * 0.6);

        let card_tex = op.peek.as_ref().and_then(|p| p.card_image.clone()).map(|img| {
            let key = format!("opening_{}_{}", op.file_name, op.file_size);
            self.contact_sheet_textures
                .entry(key.clone())
                .or_insert_with(|| {
                    ctx.load_texture(
                        format!("rsm_card_{key}"),
                        (*img).clone(),
                        TextureOptions::LINEAR,
                    )
                })
                .clone()
        });

        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_top(|ui| {
                    // Card picture slot: fixed 16:9 box, so nothing moves when the picture lands.
                    let pic_size = Vec2::new(208.0, 117.0);
                    let (pic_rect, _) = ui.allocate_exact_size(pic_size, Sense::hover());
                    match &card_tex {
                        Some(tex) => {
                            let fade = ctx.animate_bool_with_time(
                                egui::Id::new(("rsm_card_fade", &op.file_name)),
                                true,
                                0.18,
                            );
                            let ts = tex.size_vec2();
                            // cover-fit crop
                            let (rw, rh) = (pic_size.x / ts.x, pic_size.y / ts.y);
                            let uv = if rw > rh {
                                let h = rh / rw;
                                Rect::from_min_max(
                                    Pos2::new(0.0, (1.0 - h) / 2.0),
                                    Pos2::new(1.0, (1.0 + h) / 2.0),
                                )
                            } else {
                                let w = rw / rh;
                                Rect::from_min_max(
                                    Pos2::new((1.0 - w) / 2.0, 0.0),
                                    Pos2::new((1.0 + w) / 2.0, 1.0),
                                )
                            };
                            ui.painter().rect_filled(pic_rect, 6.0, skel);
                            ui.painter().image(
                                tex.id(),
                                pic_rect,
                                uv,
                                Color32::from_white_alpha((255.0 * fade) as u8),
                            );
                            ui.painter().rect_stroke(
                                pic_rect,
                                6.0,
                                Stroke::new(1.0_f32, BORDER_STRONG),
                                StrokeKind::Inside,
                            );
                        }
                        None => {
                            ui.painter().rect_filled(pic_rect, 6.0, skel);
                            if op.peek.is_some() {
                                ui.painter().text(
                                    pic_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "NO CARD PICTURE",
                                    font_mono(10.5),
                                    TEXT_MUTED,
                                );
                            }
                        }
                    }
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        match &op.peek {
                            Some(p) => {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} \u{2014} {}",
                                            p.rally_name, p.stage_name
                                        ))
                                        .font(font_extrabold(16.5))
                                        .color(TEXT_PRIMARY),
                                    );
                                    if let Some(surf) = &p.surface {
                                        let (bg, fg, br) = surface_colors(Some(surf));
                                        render_pill(ui, surf, bg, fg, br);
                                    }
                                    if let Some(km) = p.length_km {
                                        render_pill(
                                            ui,
                                            &format!("{km:.1} KM"),
                                            SURFACE_INSET,
                                            TEXT_SECONDARY,
                                            BORDER_SUBTLE,
                                        );
                                    }
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!("Maker: {}", p.maker_name))
                                        .font(font_regular(13.0))
                                        .color(TEXT_SECONDARY),
                                );
                                ui.add_space(8.0);
                                let new_short = p.incoming_version.clone();
                                match (p.version_change, &p.installed_version) {
                                    (VersionChangeKind::Upgrade, Some(old)) => {
                                        render_pill(
                                            ui,
                                            &format!("UPDATE: INSTALLED {old} -> NEW {new_short}"),
                                            GOLD_SUBTLE_BG,
                                            GOLD,
                                            GOLD_BORDER,
                                        );
                                    }
                                    (VersionChangeKind::ReinstallSame, Some(old)) => {
                                        render_pill(
                                            ui,
                                            &format!("ALREADY INSTALLED: SAME BUILD {old}"),
                                            INFO_BG,
                                            INFO_FG,
                                            INFO_BORDER,
                                        );
                                    }
                                    (VersionChangeKind::Downgrade, Some(old)) => {
                                        render_pill(
                                            ui,
                                            &format!("OLDER THAN INSTALLED {old} -> {new_short}"),
                                            AMBER_BG,
                                            AMBER_FG,
                                            AMBER_BORDER,
                                        );
                                    }
                                    _ => {
                                        render_pill(
                                            ui,
                                            &format!("NEW STAGE \u{00b7} {new_short}"),
                                            SURFACE_INSET,
                                            TEXT_PRIMARY,
                                            BORDER_STRONG,
                                        );
                                    }
                                }
                            }
                            None => {
                                for (w, h) in [(300.0, 18.0), (170.0, 13.0), (240.0, 20.0)] {
                                    let (r, _) =
                                        ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                                    ui.painter().rect_filled(r, 4.0, skel);
                                    ui.add_space(8.0);
                                }
                            }
                        }
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "{}  \u{00b7}  {}",
                                op.file_name,
                                format_gb(op.file_size)
                            ))
                            .font(font_mono(12.0))
                            .color(TEXT_MUTED),
                        );
                    });
                });
            });

        ui.add_space(14.0);

        // Check panel: true progress, speed, time left, cancel.
        let frac_target = if op.bytes_total > 0 {
            (op.bytes_done as f32 / op.bytes_total as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let frac = ctx.animate_value_with_time(
            egui::Id::new(("rsm_open_progress", &op.file_name)),
            frac_target,
            0.12,
        );
        let mut cancel_clicked = false;
        Frame::new()
            .fill(SURFACE_INSET)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(match op.phase {
                            OpeningPhase::Reading => "READING THE PACK",
                            OpeningPhase::Checking => "SAFETY CHECK",
                        })
                        .font(font_extrabold(13.0))
                        .color(TEXT_PRIMARY),
                    );
                    ui.add_space(8.0);
                    render_pill(ui, "NOT CHECKED YET", AMBER_BG, AMBER_FG, AMBER_BORDER);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{:.0} %", frac_target * 100.0))
                                .font(font_mono_bold(14.0))
                                .color(GOLD),
                        );
                    });
                });
                ui.add_space(10.0);
                let (track_rect, bar_resp) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                bar_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::ProgressIndicator,
                        true,
                        format!("Safety check {:.0} percent done", frac_target * 100.0),
                    )
                });
                ui.painter().rect_filled(track_rect, 4.0, SURFACE_ELEVATED);
                let fill_rect = Rect::from_min_size(
                    track_rect.min,
                    Vec2::new(track_rect.width() * frac, track_rect.height()),
                );
                ui.painter().rect_filled(fill_rect, 4.0, GOLD);
                // A soft light runs along the filled part while work goes on.
                if fill_rect.width() > 24.0 {
                    let x = fill_rect.min.x + (t * 0.6).fract() * fill_rect.width();
                    let glint = Rect::from_center_size(
                        Pos2::new(x, fill_rect.center().y),
                        Vec2::new(22.0, fill_rect.height()),
                    )
                    .intersect(fill_rect);
                    ui.painter().rect_filled(
                        glint,
                        4.0,
                        Color32::from_rgba_unmultiplied(255, 236, 190, 70),
                    );
                }
                ui.add_space(10.0);
                let readout = if op.bytes_per_sec > 1.0 && op.bytes_done < op.bytes_total {
                    let left = (op.bytes_total - op.bytes_done) as f64 / op.bytes_per_sec;
                    let left_txt = if left < 1.5 {
                        "about 1 s left".to_string()
                    } else if left < 90.0 {
                        format!("about {:.0} s left", left)
                    } else {
                        format!("about {:.0} min left", (left / 60.0).ceil())
                    };
                    format!(
                        "{} / {}  \u{00b7}  {:.0} MB/s  \u{00b7}  {}",
                        format_gb(op.bytes_done),
                        format_gb(op.bytes_total),
                        op.bytes_per_sec / 1_000_000.0,
                        left_txt
                    )
                } else if op.bytes_done >= op.bytes_total && op.bytes_total > 0 {
                    format!("{} checked  \u{00b7}  finishing", format_gb(op.bytes_total))
                } else {
                    format!("0 / {}  \u{00b7}  starting", format_gb(op.bytes_total))
                };
                ui.label(
                    RichText::new(readout)
                        .font(font_mono_bold(13.0))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(6.0);
                ui.label(
                    RichText::new(
                        "Every file is compared with its SHA-256 fingerprint and the game safety rules before you can install. Nothing is written to your game folder.",
                    )
                    .font(font_regular(13.0))
                    .color(TEXT_SECONDARY),
                );
                if op.queue_remaining > 0 {
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} more pack(s) waiting after this one.",
                            op.queue_remaining
                        ))
                        .font(font_regular(12.5))
                        .color(TEXT_MUTED),
                    );
                }
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    let resp = secondary_button(ui, "CANCEL", 36.0, true);
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::Button,
                            true,
                            "Cancel the check and go back to your stages",
                        )
                    });
                    if resp.clicked() {
                        cancel_clicked = true;
                    }
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new("Esc")
                            .font(font_mono(11.5))
                            .color(TEXT_MUTED),
                    );
                });
            });
        if cancel_clicked {
            self.cancel_opening(true);
        }
    }

    fn render_journal_recovery(&mut self, ui: &mut Ui, rec: &JournalRecoveryView) {
        self.render_status_banner(
            ui,
            AMBER_BG,
            AMBER_BORDER,
            AMBER_FG,
            "PREVIOUS OPERATION INTERRUPTED",
            &format!(
                "Stage '{}' ({}) stopped during step '{}'.",
                rec.stage_id, rec.operation, rec.interrupted_step
            ),
            None,
            None,
        );
        ui.add_space(14.0);
        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(&rec.detail)
                        .font(font_regular(13.5))
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "ROLL BACK TO CLEAN STATE", 38.0, true).clicked() {
                        if let Some(mgr) = self.stage_manager() {
                            let _ = mgr.recover_journal();
                            self.refresh_from_disk();
                        }
                    }
                    ui.add_space(8.0);
                    if secondary_button(ui, "RECHECK", 38.0, true).clicked() {
                        self.refresh_from_disk();
                    }
                });
            });
    }

    fn render_broken_pack(&mut self, ui: &mut Ui, bp: &BrokenPackView) {
        Frame::new()
            .fill(SURFACE_CARD)
            .stroke(Stroke::new(1.0_f32, ALERT_BORDER))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::same(22))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (badge_txt, headline_txt) = if bp.is_signature_tampered {
                    (
                        "SIGNATURE TAMPERED \u{2014} INSTALL BLOCKED",
                        "CRYPTOGRAPHIC SIGNATURE FAILED \u{2014} INSTALL BLOCKED",
                    )
                } else {
                    ("PACK REJECTED", "THIS FILE CANNOT BE INSTALLED")
                };
                render_pill(ui, badge_txt, ALERT_BG, ALERT_FG, ALERT_BORDER);
                ui.add_space(10.0);
                ui.label(
                    RichText::new(headline_txt)
                        .font(font_black(20.0))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(8.0);
                let (what, todo) = plain_words_for_pack_error(&bp.technical_reason);
                ui.label(
                    RichText::new(what)
                        .font(font_extrabold(14.5))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new(format!("What to do: {todo}"))
                        .font(font_regular(13.5))
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("File: {}", bp.file_name))
                        .font(font_mono_bold(12.5))
                        .color(TEXT_SECONDARY),
                );
                ui.add_space(10.0);
                Frame::new()
                    .fill(SURFACE_INSET)
                    .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new(&bp.technical_reason)
                                .font(font_mono(12.0))
                                .color(ALERT_FG),
                        );
                    });

                ui.add_space(12.0);
                ui.label(
                    RichText::new("No files were written to your game folder.")
                    .font(font_regular(13.0))
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(16.0);
                if secondary_button(ui, "BACK TO STAGES", 38.0, true).clicked() {
                    self.state.screen = ScreenState::StageList;
                }
            });
    }

    fn render_catalog_browser(&mut self, ui: &mut Ui) {
        let mut to_download: Option<CatalogStageView> = None;
        let mut request_refresh = false;
        let mut go_back = false;

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("COMMUNITY STAGE CATALOG")
                    .font(font_black(19.0))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(8.0);
            if self.state.catalog.trust_verified {
                render_pill(ui, "TRUST CATALOG VERIFIED", OK_BG, OK_FG, OK_BORDER);
            } else {
                render_pill(
                    ui,
                    "OFFLINE / UNVERIFIED FEED",
                    AMBER_BG,
                    AMBER_FG,
                    AMBER_BORDER,
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if compact_button(ui, "< INSTALLED", 28.0, true).clicked() {
                    go_back = true;
                }
                ui.add_space(6.0);
                if compact_button(
                    ui,
                    if self.state.catalog_loading {
                        "LOADING..."
                    } else {
                        "REFRESH"
                    },
                    28.0,
                    !self.state.catalog_loading,
                )
                .clicked()
                    && !self.headless_mode
                {
                    request_refresh = true;
                }
                ui.add_space(6.0);
                if compact_button(ui, "WEB >", 28.0, true).clicked() && !self.headless_mode {
                    open_https_url(COMMUNITY_STAGES_URL);
                }
            });
        });

        ui.add_space(6.0);
        let cache_tag = if self.state.catalog.from_cache {
            "Cached"
        } else {
            "Live"
        };
        let meta_line = match &self.state.catalog.updated_utc {
            Some(ts) => format!(
                "{} stage(s)  \u{2022}  {cache_tag} ({})  \u{2022}  Updated {}  \u{2022}  Zero telemetry  \u{2022}  Ed25519 + SHA-256",
                self.state.catalog.stages.len(),
                self.state.catalog.source_label,
                ts
            ),
            None => format!(
                "{} stage(s)  \u{2022}  {cache_tag} ({})  \u{2022}  Zero telemetry  \u{2022}  Ed25519 + SHA-256",
                self.state.catalog.stages.len(),
                self.state.catalog.source_label
            ),
        };
        ui.label(RichText::new(meta_line).font(font_mono(11.0)).color(TEXT_MUTED));

        if let Some(err) = &self.state.catalog.error {
            ui.add_space(8.0);
            Frame::new()
                .fill(AMBER_BG)
                .stroke(Stroke::new(1.0_f32, AMBER_BORDER))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(err).font(font_regular(12.0)).color(AMBER_FG));
                });
        }

        // Filter row: search + country pills (FR, PL, ES, ...) + surface pills
        ui.add_space(10.0);
        let countries = self.state.catalog.country_codes();
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.state.catalog_filter_query)
                    .hint_text("Search stages, rallies, makers...")
                    .desired_width(210.0),
            );
            ui.add_space(8.0);
            if !countries.is_empty() {
                let all_c = self.state.catalog_country_filter.is_none();
                if render_clickable_pill(
                    ui,
                    "ALL",
                    if all_c { GOLD_SUBTLE_BG } else { SURFACE_INSET },
                    if all_c { GOLD } else { TEXT_MUTED },
                    if all_c { GOLD_BORDER } else { BORDER_SUBTLE },
                )
                .clicked()
                {
                    self.state.catalog_country_filter = None;
                }
                for cc in &countries {
                    let active = self.state.catalog_country_filter.as_deref() == Some(cc.as_str());
                    if render_clickable_pill(
                        ui,
                        cc,
                        if active { GOLD_SUBTLE_BG } else { SURFACE_INSET },
                        if active { GOLD } else { TEXT_PRIMARY },
                        if active { GOLD_BORDER } else { BORDER_SUBTLE },
                    )
                    .clicked()
                    {
                        self.state.catalog_country_filter = if active {
                            None
                        } else {
                            Some(cc.clone())
                        };
                    }
                }
            }
            ui.add_space(8.0);
            for surf in ["TARMAC", "GRAVEL", "SNOW"] {
                let active = self.state.catalog_surface_filter.as_deref() == Some(surf);
                let (sbg, sfg, sborder) = surface_colors(Some(surf));
                if render_clickable_pill(
                    ui,
                    surf,
                    if active { sbg } else { SURFACE_INSET },
                    if active { sfg } else { TEXT_MUTED },
                    if active { sborder } else { BORDER_SUBTLE },
                )
                .clicked()
                {
                    self.state.catalog_surface_filter = if active {
                        None
                    } else {
                        Some(surf.to_string())
                    };
                }
            }
        });
        ui.add_space(12.0);

        // Map installed stages by stage_id -> (full_build_id, build_number)
        let installed_map: BTreeMap<String, (String, String)> = self
            .state
            .stages
            .iter()
            .filter(|s| !s.is_legacy)
            .map(|s| {
                (
                    s.stage_id.clone(),
                    (s.full_build_id.clone(), s.build_number.clone()),
                )
            })
            .collect();

        let query = self.state.catalog_filter_query.trim().to_ascii_lowercase();
        let country_filter = self.state.catalog_country_filter.clone();
        let surface_filter = self.state.catalog_surface_filter.clone();

        let mut groups: BTreeMap<String, Vec<CatalogStageView>> = BTreeMap::new();
        for st in &self.state.catalog.stages {
            if let Some(cf) = &country_filter {
                if st.country_code.as_deref() != Some(cf.as_str()) {
                    continue;
                }
            }
            if let Some(sf) = &surface_filter {
                if st.surface.as_deref() != Some(sf.as_str()) {
                    continue;
                }
            }
            if !query.is_empty()
                && !st.stage_name.to_ascii_lowercase().contains(&query)
                && !st.rally_name.to_ascii_lowercase().contains(&query)
                && !st.stage_id.to_ascii_lowercase().contains(&query)
                && !st.maker_name.to_ascii_lowercase().contains(&query)
            {
                continue;
            }
            groups
                .entry(st.rally_name.clone())
                .or_default()
                .push(st.clone());
        }

        if groups.is_empty() {
            Frame::new()
                .fill(SURFACE_CARD)
                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let msg = if self.state.catalog_loading {
                        "Loading verified community stages..."
                    } else if self.state.catalog.stages.is_empty() {
                        "No community stages cached yet. Click REFRESH when online, or drag & drop a .rsmstage file."
                    } else {
                        "No catalog stages match the active filters."
                    };
                    ui.label(
                        RichText::new(msg)
                            .font(font_regular(13.0))
                            .color(TEXT_SECONDARY),
                    );
                });
        } else {
            let can_install = self.state.game_root.is_some()
                && !self.state.game_running
                && self.state.mod_conflict.is_none()
                && self.state.unsupported_game.is_none()
                && self.worker_rx.is_none();

            for (rally_name, mut rows) in groups {
                rows.sort_by(|a, b| {
                    (
                        a.stage_order.unwrap_or(u32::MAX),
                        a.stage_name.to_ascii_lowercase(),
                        a.stage_id.as_str(),
                    )
                        .cmp(&(
                            b.stage_order.unwrap_or(u32::MAX),
                            b.stage_name.to_ascii_lowercase(),
                            b.stage_id.as_str(),
                        ))
                });
                let stage_word = if rows.len() == 1 { "STAGE" } else { "STAGES" };
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(rally_name.to_ascii_uppercase())
                            .font(font_extrabold(12.0))
                            .color(TEXT_MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("{} {stage_word}", rows.len()))
                                .font(font_mono(11.0))
                                .color(TEXT_MUTED),
                        );
                    });
                });
                ui.add_space(6.0);

                for st in rows {
                    let (surf_bg, surf_fg, surf_border) = surface_colors(st.surface.as_deref());
                    let status = st.install_status(&installed_map);
                    let card_resp = Frame::new()
                        .fill(SURFACE_CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin {
                            left: 16,
                            right: 14,
                            top: 11,
                            bottom: 11,
                        })
                        .show(ui, |ui| {
                            let card_inner_w = ui.available_width();
                            ui.set_width(card_inner_w);
                            let action_w = 192.0_f32;
                            let info_w = (card_inner_w - action_w - STAGE_CARD_COL_GAP)
                                .max(STAGE_CARD_MIN_INFO_W);
                            ui.horizontal_top(|ui| {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(info_w, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.set_width(info_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&st.stage_name)
                                                    .font(font_extrabold(15.0))
                                                    .color(TEXT_PRIMARY),
                                            )
                                            .wrap(),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.y = 6.0;
                                            if let Some(cc) = &st.country_code {
                                                render_pill(
                                                    ui,
                                                    cc,
                                                    INFO_BG,
                                                    INFO_FG,
                                                    INFO_BORDER,
                                                );
                                            }
                                            if let Some(surf) = &st.surface {
                                                render_pill(
                                                    ui,
                                                    surf,
                                                    surf_bg,
                                                    surf_fg,
                                                    surf_border,
                                                );
                                            }
                                            if let Some(km) = st.length_km {
                                                render_pill(
                                                    ui,
                                                    &format!("{km:.1} KM"),
                                                    SURFACE_INSET,
                                                    TEXT_SECONDARY,
                                                    BORDER_SUBTLE,
                                                );
                                            }
                                            if st.pack_kind == PackKind::Recipe {
                                                render_pill(
                                                    ui,
                                                    "CLEAN-ROOM RECIPE",
                                                    INFO_BG,
                                                    INFO_FG,
                                                    INFO_BORDER,
                                                );
                                            }
                                            match st.trust_badge {
                                                CatalogTrustBadge::VerifiedCatalog => {
                                                    render_pill(
                                                        ui,
                                                        "VERIFIED \u{00b7} CATALOG",
                                                        OK_BG,
                                                        OK_FG,
                                                        OK_BORDER,
                                                    );
                                                }
                                                CatalogTrustBadge::Revoked => {
                                                    render_pill(
                                                        ui,
                                                        "REVOKED",
                                                        ALERT_BG,
                                                        ALERT_FG,
                                                        ALERT_BORDER,
                                                    );
                                                }
                                                CatalogTrustBadge::Unverified => {
                                                    render_pill(
                                                        ui,
                                                        "UNVERIFIED",
                                                        AMBER_BG,
                                                        AMBER_FG,
                                                        AMBER_BORDER,
                                                    );
                                                }
                                            }
                                            if matches!(
                                                status,
                                                CatalogInstallStatus::UpdateAvailable { .. }
                                            ) {
                                                render_pill(
                                                    ui,
                                                    "UPDATE AVAILABLE",
                                                    GOLD_SUBTLE_BG,
                                                    GOLD,
                                                    GOLD_BORDER,
                                                );
                                            }
                                        });
                                        ui.add_space(5.0);
                                        let mut meta_parts = vec![format!("By {}", st.maker_name)];
                                        if let Some(bn) = &st.build_number {
                                            meta_parts.push(bn.clone());
                                        }
                                        if let Some(short) = st.short_build_id() {
                                            meta_parts.push(short.to_string());
                                        }
                                        if let Some(sz) = st.size_bytes {
                                            meta_parts.push(format_gb(sz));
                                        }
                                        ui.label(
                                            RichText::new(meta_parts.join("  \u{2022}  "))
                                                .font(font_mono(11.0))
                                                .color(TEXT_MUTED),
                                        );
                                        if let Some(sum) = &st.summary {
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(sum)
                                                    .font(font_regular(12.0))
                                                    .color(TEXT_SECONDARY),
                                            );
                                        }
                                    },
                                );

                                ui.allocate_ui_with_layout(
                                    Vec2::new(ui.available_width().max(action_w), 0.0),
                                    Layout::top_down(Align::Max),
                                    |ui| {
                                        let has_dl = st.download_url.is_some();
                                        let not_revoked =
                                            st.trust_badge != CatalogTrustBadge::Revoked;
                                        match &status {
                                            CatalogInstallStatus::InstalledUpToDate => {
                                                render_pill(
                                                    ui,
                                                    "INSTALLED",
                                                    OK_BG,
                                                    OK_FG,
                                                    OK_BORDER,
                                                );
                                            }
                                            CatalogInstallStatus::UpdateAvailable { .. } => {
                                                let enabled = can_install && has_dl && not_revoked;
                                                if primary_button(ui, "UPDATE", 30.0, enabled)
                                                    .clicked()
                                                {
                                                    to_download = Some(st.clone());
                                                }
                                            }
                                            CatalogInstallStatus::NotInstalled => {
                                                if has_dl {
                                                    let enabled = can_install && not_revoked;
                                                    if primary_button(
                                                        ui,
                                                        "DOWNLOAD & INSTALL",
                                                        30.0,
                                                        enabled,
                                                    )
                                                    .clicked()
                                                    {
                                                        to_download = Some(st.clone());
                                                    }
                                                } else if let Some(page) = &st.page_url {
                                                    if compact_button(ui, "OPEN PAGE >", 30.0, true)
                                                        .clicked()
                                                        && !self.headless_mode
                                                    {
                                                        open_https_url(page);
                                                    }
                                                }
                                            }
                                        }
                                    },
                                );
                            });
                        });

                    let c_rect = card_resp.response.rect;
                    let strip = Rect::from_min_max(
                        Pos2::new(c_rect.min.x, c_rect.min.y + 4.0),
                        Pos2::new(c_rect.min.x + 3.0, c_rect.max.y - 4.0),
                    );
                    ui.painter().rect_filled(strip, 1.5, surf_fg);
                    ui.add_space(8.0);
                }
                ui.add_space(10.0);
            }
        }

        if go_back {
            self.state.screen = ScreenState::StageList;
        } else if request_refresh {
            self.start_catalog_refresh();
        } else if let Some(stage) = to_download {
            self.start_catalog_download_and_install(stage);
        }
    }

    /// Explicit user confirmation dialog for `rsm-manager://install/<stage_id>` deep-links.
    /// Guarantees ZERO automatic downloads without explicit confirmation.
    fn render_deep_link_confirm_overlay(&mut self, ctx: &egui::Context) {
        let Some(stage_id) = self.state.deep_link_stage_id.clone() else {
            return;
        };
        let found = self.state.catalog.find_stage(&stage_id).cloned();
        let screen_rect = ctx.screen_rect();
        egui::Area::new(egui::Id::new("rsm_deeplink_scrim"))
            .order(egui::Order::Middle)
            .fade_in(false)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 10, 14, 185),
                );
            });

        let mut cancel = false;
        let mut confirm_stage: Option<CatalogStageView> = None;

        egui::Area::new(egui::Id::new("rsm_deeplink_modal"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.5_f32, GOLD_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        render_pill(
                            ui,
                            "DEEP-LINK INSTALL REQUEST",
                            GOLD_SUBTLE_BG,
                            GOLD,
                            GOLD_BORDER,
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!("rsm-manager://install/{stage_id}"))
                                .font(font_mono_bold(13.0))
                                .color(TEXT_MUTED),
                        );
                        ui.add_space(10.0);

                        if let Some(st) = &found {
                            ui.label(
                                RichText::new(format!("{} \u{2014} {}", st.rally_name, st.stage_name))
                                    .font(font_black(17.5))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                if let Some(cc) = &st.country_code {
                                    render_pill(ui, cc, INFO_BG, INFO_FG, INFO_BORDER);
                                }
                                if let Some(surf) = &st.surface {
                                    let (bg, fg, bd) = surface_colors(Some(surf));
                                    render_pill(ui, surf, bg, fg, bd);
                                }
                                if let Some(km) = st.length_km {
                                    render_pill(
                                        ui,
                                        &format!("{km:.1} KM"),
                                        SURFACE_INSET,
                                        TEXT_SECONDARY,
                                        BORDER_SUBTLE,
                                    );
                                }
                                match st.trust_badge {
                                    CatalogTrustBadge::VerifiedCatalog => {
                                        render_pill(
                                            ui,
                                            "VERIFIED \u{00b7} CATALOG",
                                            OK_BG,
                                            OK_FG,
                                            OK_BORDER,
                                        );
                                    }
                                    CatalogTrustBadge::Revoked => {
                                        render_pill(
                                            ui,
                                            "REVOKED \u{2014} BLOCKED",
                                            ALERT_BG,
                                            ALERT_FG,
                                            ALERT_BORDER,
                                        );
                                    }
                                    CatalogTrustBadge::Unverified => {
                                        render_pill(
                                            ui,
                                            "UNVERIFIED \u{2014} BLOCKED",
                                            AMBER_BG,
                                            AMBER_FG,
                                            AMBER_BORDER,
                                        );
                                    }
                                }
                            });
                            ui.add_space(8.0);
                            if let Some(sha) = &st.sha256 {
                                ui.label(
                                    RichText::new(format!(
                                        "SHA-256: {}...  \u{2022}  Maker: {}",
                                        &sha[..sha.len().min(16)],
                                        st.maker_name
                                    ))
                                    .font(font_mono(11.5))
                                    .color(TEXT_MUTED),
                                );
                            }
                            ui.add_space(10.0);
                            let can_confirm = st.trust_badge == CatalogTrustBadge::VerifiedCatalog
                                && st.download_url.is_some()
                                && self.state.game_root.is_some()
                                && !self.state.game_running;
                            let msg = if st.trust_badge == CatalogTrustBadge::VerifiedCatalog {
                                "No files have been downloaded yet. Confirm below to download, verify SHA-256 & Ed25519 trust, and install this stage."
                            } else {
                                "Only TrustCatalog-verified stages may be installed via deep-link."
                            };
                            ui.label(
                                RichText::new(msg)
                                    .font(font_regular(12.5))
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                if primary_button(
                                    ui,
                                    "CONFIRM DOWNLOAD & INSTALL",
                                    36.0,
                                    can_confirm,
                                )
                                .clicked()
                                {
                                    confirm_stage = Some(st.clone());
                                }
                                ui.add_space(8.0);
                                if secondary_button(ui, "CANCEL", 36.0, true).clicked() {
                                    cancel = true;
                                }
                            });
                        } else {
                            let msg = if self.state.catalog_loading {
                                format!(
                                    "Looking up verified stage '{stage_id}' in the official catalog..."
                                )
                            } else {
                                format!(
                                    "Stage '{stage_id}' was not found in the verified community catalog. No download was started."
                                )
                            };
                            ui.label(
                                RichText::new(msg)
                                    .font(font_regular(13.0))
                                    .color(TEXT_SECONDARY),
                            );
                            ui.add_space(16.0);
                            if secondary_button(ui, "CLOSE", 36.0, true).clicked() {
                                cancel = true;
                            }
                        }
                    });
            });

        if let Some(st) = confirm_stage {
            self.state.deep_link_stage_id = None;
            self.start_catalog_download_and_install(st);
        } else if cancel {
            self.state.deep_link_stage_id = None;
        }
    }

    /// Clear guidance overlay when a clean-room `pack_kind: "recipe"` pack needs local `retoc` / `.usmap`.
    fn render_recipe_tools_overlay(&mut self, ctx: &egui::Context) {
        let Some((stage_name, guidance, tools_dir)) = self.state.recipe_tools_modal.clone() else {
            return;
        };
        let screen_rect = ctx.screen_rect();
        egui::Area::new(egui::Id::new("rsm_recipe_tools_scrim"))
            .order(egui::Order::Middle)
            .fade_in(false)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 10, 14, 185),
                );
            });

        let mut close = false;
        egui::Area::new(egui::Id::new("rsm_recipe_tools_modal"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.5_f32, AMBER_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(520.0);
                        render_pill(
                            ui,
                            "CLEAN-ROOM RECIPE \u{2014} USER TOOLS NEEDED",
                            AMBER_BG,
                            AMBER_FG,
                            AMBER_BORDER,
                        );
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(stage_name)
                                .font(font_black(17.0))
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(&guidance)
                                .font(font_regular(12.5))
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(16.0);
                        ui.horizontal(|ui| {
                            if primary_button(ui, "OPEN TOOLS FOLDER", 36.0, true).clicked()
                                && !self.headless_mode
                            {
                                let _ = std::fs::create_dir_all(&tools_dir);
                                open_folder(&tools_dir);
                            }
                            ui.add_space(8.0);
                            if secondary_button(ui, "CLOSE", 36.0, true).clicked() {
                                close = true;
                            }
                        });
                    });
            });

        if close {
            self.state.recipe_tools_modal = None;
        }
    }

    fn render_about_overlay(&mut self, ctx: &egui::Context) {
        let screen_rect = ctx.screen_rect();
        egui::Area::new(egui::Id::new("rsm_about_scrim"))
            .order(egui::Order::Middle)
            .fade_in(false)
            .fixed_pos(screen_rect.min)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(8, 10, 14, 175),
                );
            });

        let (settings_display, logs_display) = if self.headless_mode {
            (
                r"%APPDATA%\RSM_StageManager\settings.json".to_string(),
                r"%APPDATA%\RSM_StageManager\logs".to_string(),
            )
        } else {
            (
                settings_path().display().to_string(),
                logs_dir().display().to_string(),
            )
        };

        egui::Area::new(egui::Id::new("rsm_about_modal"))
            .order(egui::Order::Foreground)
            .fade_in(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.5_f32, BORDER_STRONG))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(24))
                    .show(ui, |ui| {
                        ui.set_width(540.0);
                        ui.label(
                            RichText::new("RSM STAGE MANAGER")
                                .font(font_black(19.0))
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "Version {}  \u{2022}  Pack format v1  \u{2022}  11-Table Zen IoStore Engine",
                                env!("CARGO_PKG_VERSION")
                            ))
                            .font(font_mono(11.5))
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("Created by El Corto Maltese (Rally Studio Maker).")
                                .font(font_regular(13.5))
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(kofi_url_str())
                                .font(font_mono_bold(12.0))
                                .color(GOLD),
                        );
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new(format!("Settings: {settings_display}"))
                                .font(font_mono(11.5))
                                .color(TEXT_MUTED),
                        );
                        ui.label(
                            RichText::new(format!("Logs:     {logs_display}"))
                                .font(font_mono(11.5))
                                .color(TEXT_MUTED),
                        );
                        if let Some(upd_status) = &self.state.manager_update_status {
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(format!("Updates:  {upd_status}"))
                                    .font(font_mono(11.5))
                                    .color(GOLD),
                            );
                        }
                        ui.add_space(18.0);
                        ui.horizontal_wrapped(|ui| {
                            let can_check = !self.state.manager_update_checking
                                && !self.state.manager_update_applying;
                            let check_lbl = if self.state.manager_update_checking {
                                "CHECKING..."
                            } else {
                                "CHECK FOR UPDATES"
                            };
                            if secondary_button(ui, check_lbl, 34.0, can_check).clicked()
                                && !self.headless_mode
                            {
                                self.start_manager_update_check(true);
                            }
                            ui.add_space(6.0);
                            if secondary_button(ui, "COPY DIAGNOSTICS", 34.0, true).clicked()
                                && !self.headless_mode
                            {
                                let diag = format!(
                                    "RSM Stage Manager v{} | format v1 | build {:?}",
                                    env!("CARGO_PKG_VERSION"),
                                    self.state.game_build_id
                                );
                                ctx.copy_text(diag);
                            }
                            ui.add_space(6.0);
                            if secondary_button(ui, "OPEN LOGS", 34.0, true).clicked()
                                && !self.headless_mode
                            {
                                let d = logs_dir();
                                let _ = std::fs::create_dir_all(&d);
                                open_folder(&d);
                            }
                            ui.add_space(6.0);
                            if primary_button(ui, "CLOSE", 34.0, true).clicked() {
                                self.state.about_open = false;
                            }
                        });
                    });
            });
    }

    fn render_contact_sheet_overlay(&mut self, ctx: &egui::Context) {
        let Some((key, title, subtitle, jpg_bytes)) = self.contact_sheet_modal.clone() else {
            return;
        };
        let tex = self.get_or_load_contact_sheet_texture(ctx, &key, &jpg_bytes);
        let screen_rect = ctx.screen_rect();
        egui::Area::new(egui::Id::new("rsm_contact_sheet_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::ZERO)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen_rect,
                    0.0,
                    Color32::from_rgba_unmultiplied(0x0a, 0x0c, 0x10, 210),
                );
            });

        let mut close = false;
        egui::Area::new(egui::Id::new("rsm_contact_sheet_dialog"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.5_f32, OK_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(18))
                    .show(ui, |ui| {
                        let max_w = (screen_rect.width() - 96.0).clamp(360.0, 920.0);
                        let max_h = (screen_rect.height() * 0.80 - 96.0).clamp(180.0, 560.0);
                        ui.set_max_width(max_w);
                        ui.horizontal(|ui| {
                            render_pill(ui, "ART APPROVED", OK_BG, OK_FG, OK_BORDER);
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(&title)
                                    .font(font_black(16.0))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if compact_button(ui, "CLOSE", 28.0, true).clicked() {
                                    close = true;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "{subtitle}  \u{2022}  Embedded meta/contact_sheet_menu_art.jpg (SHA-256 verified)"
                            ))
                            .font(font_mono(11.0))
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(10.0);
                        ScrollArea::both()
                            .id_salt("rsm_contact_sheet_modal_scroll")
                            .max_width(max_w)
                            .max_height(max_h)
                            .show(ui, |ui| {
                                if let Some(t) = &tex {
                                    let sz = t.size_vec2();
                                    let scale = (max_w / sz.x.max(1.0))
                                        .min(max_h / sz.y.max(1.0))
                                        .min(1.0);
                                    let disp = Vec2::new(
                                        (sz.x * scale).max(200.0),
                                        (sz.y * scale).max(120.0),
                                    );
                                    ui.add(
                                        egui::Image::new((t.id(), disp))
                                            .corner_radius(CornerRadius::same(4)),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(
                                            "Unable to decode embedded contact sheet image.",
                                        )
                                        .font(font_regular(12.5))
                                        .color(AMBER_FG),
                                    );
                                }
                            });
                    });
            });
        if close {
            self.contact_sheet_modal = None;
        }
    }

    fn render_self_check_failed(&mut self, ctx: &egui::Context, reason: &str) {
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_TOPBAR).inner_margin(Margin::same(40)))
            .show(ctx, |ui| {
                let r = ui.max_rect();
                draw_tricolour_bar(
                    ui.painter(),
                    Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(r.max.x + 40.0, 3.0)),
                );
                ui.add_space(32.0);
                render_pill(
                    ui,
                    "INTEGRITY CHECK FAILED",
                    ALERT_BG,
                    ALERT_FG,
                    ALERT_BORDER,
                );
                ui.add_space(14.0);
                ui.label(
                    RichText::new("RSM STAGE MANAGER CANNOT START")
                        .font(font_black(24.0))
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(10.0);
                ui.label(
                    RichText::new(
                        "The startup self-check detected a modified or corrupted embedded component. All stage operations are disabled.",
                    )
                    .font(font_regular(14.0))
                    .color(TEXT_SECONDARY),
                );
                ui.add_space(16.0);
                Frame::new()
                    .fill(SURFACE_CARD)
                    .stroke(Stroke::new(1.0_f32, ALERT_BORDER))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().min(760.0));
                        ui.label(
                            RichText::new(reason)
                                .font(font_mono(12.5))
                                .color(ALERT_FG),
                        );
                    });
                ui.add_space(14.0);
                ui.label(
                    RichText::new(
                        "Re-download the official RSM Stage Manager package from Rally Studio Maker.",
                    )
                    .font(font_regular(13.5))
                    .color(TEXT_PRIMARY),
                );
                ui.add_space(22.0);
                ui.horizontal(|ui| {
                    if primary_button(ui, "COPY DIAGNOSTICS", 38.0, true).clicked()
                        && !self.headless_mode
                    {
                        ctx.copy_text(format!("RSM Stage Manager integrity check failed: {reason}"));
                    }
                    ui.add_space(8.0);
                    if secondary_button(ui, "EXIT", 38.0, true).clicked() && !self.headless_mode {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
    }

    fn draw_section_header(&self, ui: &mut Ui, title: &str) {
        ui.label(
            RichText::new(title)
                .font(font_black(20.0))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        let r = ui.available_rect_before_wrap();
        ui.painter().line_segment(
            [r.min, Pos2::new(r.max.x, r.min.y)],
            Stroke::new(1.0_f32, BORDER_SUBTLE),
        );
    }
}

impl eframe::App for RsmManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render_ui(ctx);
    }
}

#[cfg(test)]
mod tests {
    #[path = "../../../../rsm-core/tests/support/pack_builder.rs"]
    mod pack_builder;

    use super::*;
    use tempfile::TempDir;

    fn headless_app_with_game(tmp: &TempDir) -> RsmManagerApp {
        let game_root = tmp.path().join("ACR");
        let mods_dir = game_root.join("acr").join("Content").join("Paks").join("~mods");
        std::fs::create_dir_all(&mods_dir).unwrap();
        let state = AppViewState {
            screen: ScreenState::StageList,
            game_root: Some(game_root),
            game_build_id: Some("26756580".to_string()),
            mods_dir: Some(mods_dir),
            drive_free_bytes: 50_000_000_000,
            drive_label: "G:\\".to_string(),
            ..Default::default()
        };
        RsmManagerApp::new_headless(state)
    }

    fn build_small_pack(work: &Path, stage_id: &str, track_name: &str) -> PathBuf {
        pack_builder::build_test_rsmstage(
            work,
            "rsmtestrally",
            stage_id,
            "b4-20261217-1530",
            "RsmTestRally",
            "RSM Test Rally",
            &format!("RsmTest{stage_id}"),
            track_name,
            None,
            0,
        )
    }

    fn run_frame(ctx: &egui::Context, app: &mut RsmManagerApp) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 760.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.render_ui(ctx));
    }

    #[test]
    fn open_pack_shows_peek_card_progress_and_reaches_action_preview() {
        let tmp = TempDir::new().unwrap();
        let pack = build_small_pack(tmp.path(), "peekui", "SS2 Espalion");
        let file_size = std::fs::metadata(&pack).unwrap().len();
        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        // 1. Intermediate Peek + Progress state renders real card info on OpeningPack screen.
        let mut app = headless_app_with_game(&tmp);
        let peek = peek_rsmstage(&pack).unwrap();
        let (tx, rx) = mpsc::channel();
        app.state.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: pack.file_name().unwrap().to_string_lossy().to_string(),
            file_size,
            phase: OpeningPhase::Reading,
            peek: None,
            bytes_done: 0,
            bytes_total: file_size,
            bytes_per_sec: 0.0,
            queue_remaining: 0,
        });
        app.open_rx = Some(rx);
        app.open_cancel = Some(Arc::new(AtomicBool::new(false)));
        app.open_path = Some(pack.clone());
        app.open_started = Some(Instant::now());

        tx.send(OpenEvent::Peek(Box::new(peek), None)).unwrap();
        tx.send(OpenEvent::Progress {
            done: file_size / 2,
            total: file_size,
        })
        .unwrap();
        run_frame(&ctx, &mut app);

        match &app.state.screen {
            ScreenState::OpeningPack(v) => {
                assert_eq!(v.phase, OpeningPhase::Checking);
                assert_eq!(v.bytes_done, file_size / 2);
                assert_eq!(v.bytes_total, file_size);
                let summary = v.peek.as_ref().expect("peek card must be populated");
                assert_eq!(summary.stage_name, "SS2 Espalion");
                assert_eq!(summary.rally_name, "RSM Test Rally");
                assert_eq!(summary.maker_name, "Rally Studio Maker");
                assert_eq!(summary.length_km, Some(10.3));
                assert_eq!(summary.version_change, VersionChangeKind::NewInstall);
            }
            other => panic!("expected OpeningPack with peek card, got {other:?}"),
        }

        // 2. Full inline headless open: immediately switches to OpeningPack, then resolves to ActionPreview.
        let mut app = headless_app_with_game(&tmp);
        assert!(app.verify_cache.is_none(), "headless default must not touch AppData cache");
        app.open_pack_preview(pack.clone());
        match &app.state.screen {
            ScreenState::OpeningPack(v) => {
                assert_eq!(v.phase, OpeningPhase::Reading);
                assert_eq!(v.file_size, file_size);
                assert!(v.peek.is_none());
            }
            other => panic!("open_pack_preview must immediately enter OpeningPack, got {other:?}"),
        }

        run_frame(&ctx, &mut app);
        match &app.state.screen {
            ScreenState::ActionPreview(preview) => {
                assert_eq!(preview.stage_name, "SS2 Espalion");
                assert_eq!(preview.rally_name, "RSM Test Rally");
                assert_eq!(preview.target_stage_id, "peekui");
                assert!(!preview.files.is_empty());
                assert!(!app.last_open_from_cache);
            }
            other => panic!("expected ActionPreview after poll, got {other:?}"),
        }
    }

    #[test]
    fn cancel_opening_stops_worker_clears_queue_and_returns_to_stage_list() {
        let tmp = TempDir::new().unwrap();
        let pack = build_small_pack(tmp.path(), "cancelui", "Cancel Stage");
        let queued = tmp.path().join("second.rsmstage");
        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        // 1. User clicks Cancel / Esc during opening: sets cancel flag, clears queue, returns to StageList.
        let mut app = headless_app_with_game(&tmp);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel::<OpenEvent>();
        app.open_rx = Some(rx);
        app.open_cancel = Some(cancel_flag.clone());
        app.open_path = Some(pack.clone());
        app.open_started = Some(Instant::now());
        app.pending_pack_queue.push_back(queued);
        app.state.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "cancel.rsmstage".to_string(),
            file_size: 1024,
            phase: OpeningPhase::Checking,
            peek: None,
            bytes_done: 256,
            bytes_total: 1024,
            bytes_per_sec: 0.0,
            queue_remaining: 1,
        });

        app.cancel_opening(true);
        assert!(cancel_flag.load(AtomicOrdering::Relaxed));
        assert!(app.open_rx.is_none());
        assert!(app.pending_pack_queue.is_empty());
        assert!(matches!(app.state.screen, ScreenState::StageList));
        assert!(app
            .state
            .status_note
            .as_deref()
            .unwrap_or_default()
            .contains("Check stopped"));

        // 2. Worker cancelled mid-run emits Cancelled -> returns calmly to StageList (NOT BrokenPack).
        let mut app = headless_app_with_game(&tmp);
        let (tx, rx) = mpsc::channel();
        let pre_cancelled = AtomicBool::new(true);
        run_open_worker(&pack, None, &pre_cancelled, &tx);
        app.open_rx = Some(rx);
        app.open_cancel = Some(Arc::new(AtomicBool::new(true)));
        app.open_path = Some(pack.clone());
        app.state.screen = ScreenState::OpeningPack(OpeningPackView {
            file_name: "cancel.rsmstage".to_string(),
            file_size: 1024,
            phase: OpeningPhase::Reading,
            peek: None,
            bytes_done: 0,
            bytes_total: 1024,
            bytes_per_sec: 0.0,
            queue_remaining: 0,
        });
        run_frame(&ctx, &mut app);
        assert!(matches!(app.state.screen, ScreenState::StageList));

        // 3. Leaving OpeningPack screen while worker is active silently cancels it.
        let mut app = headless_app_with_game(&tmp);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (_tx, rx) = mpsc::channel::<OpenEvent>();
        app.open_rx = Some(rx);
        app.open_cancel = Some(cancel_flag.clone());
        app.state.screen = ScreenState::StageList;
        run_frame(&ctx, &mut app);
        assert!(cancel_flag.load(AtomicOrdering::Relaxed));
        assert!(app.open_rx.is_none());
    }

    #[test]
    fn drop_filters_non_rsmstage_files_and_queues_valid_packs() {
        let tmp = TempDir::new().unwrap();
        let txt = tmp.path().join("readme.txt");
        let zip = tmp.path().join("archive.zip");
        std::fs::write(&txt, b"hello").unwrap();
        std::fs::write(&zip, b"not a stage").unwrap();
        let pack = build_small_pack(tmp.path(), "dropui", "Dropped Stage");

        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        // 1. Only non-.rsmstage files dropped: rejected with calm status note, stays on StageList.
        let mut app = headless_app_with_game(&tmp);
        app.handle_dropped_paths(vec![txt.clone(), zip.clone()]);
        assert!(matches!(app.state.screen, ScreenState::StageList));
        assert!(app.pending_pack_queue.is_empty());
        let note = app.state.status_note.as_deref().unwrap_or_default();
        assert!(note.contains("Only .rsmstage"), "unexpected note: {note}");
        assert!(note.contains("readme.txt") && note.contains("archive.zip"));

        // 2. Mixed drop (non-pack + valid .rsmstage): reports skipped file and opens the valid pack.
        let mut app = headless_app_with_game(&tmp);
        app.handle_dropped_paths(vec![txt, pack]);
        assert!(matches!(app.state.screen, ScreenState::OpeningPack(_)));
        let note = app.state.status_note.as_deref().unwrap_or_default();
        assert!(note.contains("readme.txt"), "skipped file must be reported: {note}");
        run_frame(&ctx, &mut app);
        match &app.state.screen {
            ScreenState::ActionPreview(preview) => {
                assert_eq!(preview.stage_name, "Dropped Stage");
            }
            other => panic!("expected ActionPreview for valid dropped pack, got {other:?}"),
        }
    }

    #[test]
    fn broken_and_damaged_packs_enter_error_state_with_plain_words() {
        let tmp = TempDir::new().unwrap();
        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        // 1. Corrupt non-zip .rsmstage -> PeekFailed -> BrokenPack.
        let garbage = tmp.path().join("not_a_zip.rsmstage");
        std::fs::write(&garbage, b"this is definitely not a zip archive").unwrap();
        let mut app = headless_app_with_game(&tmp);
        app.open_pack_preview(garbage);
        run_frame(&ctx, &mut app);
        match &app.state.screen {
            ScreenState::BrokenPack(bp) => {
                assert_eq!(bp.file_name, "not_a_zip.rsmstage");
                assert!(!bp.is_signature_tampered);
                let (what, fix) = plain_words_for_pack_error(&bp.technical_reason);
                assert!(!what.is_empty() && !fix.is_empty());
            }
            other => panic!("expected BrokenPack for corrupt file, got {other:?}"),
        }
        // Render BrokenPack screen itself to verify zero UI panics.
        run_frame(&ctx, &mut app);

        // 2. Valid zip whose .ucas payload was damaged after packing -> peek succeeds, check fails -> BrokenPack.
        let pack = build_small_pack(tmp.path(), "corruptui", "Damaged Stage");
        let mut bytes = std::fs::read(&pack).unwrap();
        let marker = b"STAGE_zz_rsm_rsmtestrally_corruptui_P";
        let at = bytes
            .windows(marker.len())
            .position(|w| w == marker)
            .expect("payload marker in pack");
        bytes[at] ^= 0xFF;
        let damaged = tmp.path().join("damaged_payload.rsmstage");
        std::fs::write(&damaged, &bytes).unwrap();

        let mut app = headless_app_with_game(&tmp);
        app.open_pack_preview(damaged);
        run_frame(&ctx, &mut app);
        match &app.state.screen {
            ScreenState::BrokenPack(bp) => {
                assert_eq!(bp.file_name, "damaged_payload.rsmstage");
                assert!(!bp.is_signature_tampered);
                let (what, _fix) = plain_words_for_pack_error(&bp.technical_reason);
                assert!(
                    what.to_ascii_lowercase().contains("damaged"),
                    "expected plain damaged wording, got '{what}' for reason '{}'",
                    bp.technical_reason
                );
            }
            other => panic!("expected BrokenPack for damaged payload, got {other:?}"),
        }
        run_frame(&ctx, &mut app);
    }

    #[test]
    fn verify_cache_hits_on_second_open_and_headless_default_is_none() {
        let tmp = TempDir::new().unwrap();
        let pack = build_small_pack(tmp.path(), "cacheui", "Cached Stage");
        let cache_dir = tmp.path().join("verify_cache");
        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        // 1. Headless default has verify_cache = None: never writes cache, never hits cache.
        let mut app = headless_app_with_game(&tmp);
        assert!(app.verify_cache.is_none());
        app.open_pack_preview(pack.clone());
        run_frame(&ctx, &mut app);
        assert!(matches!(app.state.screen, ScreenState::ActionPreview(_)));
        assert!(!app.last_open_from_cache);
        app.state.screen = ScreenState::StageList;
        app.open_pack_preview(pack.clone());
        run_frame(&ctx, &mut app);
        assert!(matches!(app.state.screen, ScreenState::ActionPreview(_)));
        assert!(!app.last_open_from_cache);

        // 2. With an explicit VerifyCache: first open stores, second open hits the cache.
        let mut app = headless_app_with_game(&tmp);
        app.verify_cache = Some(VerifyCache::new(&cache_dir));

        app.open_pack_preview(pack.clone());
        run_frame(&ctx, &mut app);
        assert!(matches!(app.state.screen, ScreenState::ActionPreview(_)));
        assert!(!app.last_open_from_cache, "first open must run full check");
        assert!(
            cache_dir.join(rsm_core::verify_cache::VERIFY_CACHE_FILENAME).exists(),
            "first open must persist verify_cache.json"
        );

        app.state.screen = ScreenState::StageList;
        app.open_pack_preview(pack);
        run_frame(&ctx, &mut app);
        assert!(matches!(app.state.screen, ScreenState::ActionPreview(_)));
        assert!(app.last_open_from_cache, "second open of unchanged file must hit cache");
    }

    #[test]
    fn manager_update_banner_renders_cleanly_in_available_and_error_states() {
        let tmp = TempDir::new().unwrap();
        let ctx = egui::Context::default();
        crate::theme::install_fonts_and_style(&ctx);

        let mut app = headless_app_with_game(&tmp);
        app.state.manager_update_available = Some(crate::updater::UpdateManifest {
            schema: crate::updater::UPDATE_MANIFEST_SCHEMA.to_string(),
            version: "0.1.5".to_string(),
            released_at: "2026-12-22T09:00:00Z".to_string(),
            zip_url: "https://rallystudiomaker.com/downloads/RSM_StageManager_v0.1.5_win64.zip"
                .to_string(),
            zip_sha256: "a".repeat(64),
            zip_bytes: Some(5_000_000),
            notes: vec![
                "In-app 1-click auto-updater".to_string(),
                "SHA-256 verified staging".to_string(),
            ],
        });

        // Renders cleanly at standard and compact viewports
        for (w, h) in [(1200.0_f32, 760.0_f32), (1024.0_f32, 640.0_f32), (860.0_f32, 580.0_f32)] {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| app.render_ui(ctx));
        }

        // Error fallback state (e.g. read-only install directory) renders cleanly too
        app.state.manager_update_error = Some(
            "Folder 'C:\\Program Files\\RSM' is not writable. Open the Download page to update manually."
                .to_string(),
        );
        run_frame(&ctx, &mut app);

        // Dismissing hides the banner when no active error remains
        app.state.manager_update_dismissed = true;
        app.state.manager_update_error = None;
        run_frame(&ctx, &mut app);
    }

    #[test]
    fn discover_startup_packs_collects_cli_and_beside_exe_sorted_and_deduplicated() {
        let tmp = TempDir::new().unwrap();
        let dir = tmp.path();

        let p_a = dir.join("alpha.rsmstage");
        let p_b = dir.join("beta.RSMSTAGE");
        let p_txt = dir.join("readme.txt");
        std::fs::write(&p_a, b"a").unwrap();
        std::fs::write(&p_b, b"b").unwrap();
        std::fs::write(&p_txt, b"txt").unwrap();

        let args = vec![
            "rsm-manager.exe".to_string(),
            "--some-flag".to_string(),
            p_b.to_string_lossy().into_owned(),
            p_txt.to_string_lossy().into_owned(),
        ];

        let (cli, beside) = discover_startup_packs(&args, Some(dir));
        assert_eq!(cli.len(), 1);
        assert_eq!(cli[0], p_b);
        assert_eq!(beside.len(), 1);
        assert_eq!(beside[0], p_a);
    }

    #[test]
    fn compact_viewport_keeps_action_preview_cta_visible_and_scrolls_vertically() {
        let fixtures = crate::state::all_screenshot_fixtures();
        let (_, preview_state) = fixtures
            .into_iter()
            .find(|(name, _)| *name == "07_action_preview")
            .expect("07_action_preview fixture must exist");

        for (w, h) in [(1180.0_f32, 680.0_f32), (1024.0_f32, 640.0_f32)] {
            let ctx = egui::Context::default();
            crate::theme::install_fonts_and_style(&ctx);
            let mut app = RsmManagerApp::new_headless(preview_state.clone());

            let base_input = || egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            };

            // Warm up layout
            let _ = ctx.run(base_input(), |ctx| app.render_ui(ctx));
            let _ = ctx.run(base_input(), |ctx| app.render_ui(ctx));

            // 1. Sticky Install/Update CTA must be strictly inside the visible viewport!
            let btn_rect = app
                .last_confirm_button_rect
                .expect("confirm button rect must be recorded on ActionPreview");
            assert!(
                btn_rect.min.y >= 0.0 && btn_rect.max.y <= h,
                "confirm button clipped at {w}x{h}: rect={btn_rect:?}"
            );
            assert!(
                btn_rect.min.x >= 0.0 && btn_rect.max.x <= w - RIGHT_RAIL_WIDTH,
                "confirm button overlapped right rail at {w}x{h}: rect={btn_rect:?}"
            );

            // 2. Mouse wheel over main content area must scroll vertically when overflowing (at 1024x640)
            let mut wheel_input = base_input();
            wheel_input.events.push(egui::Event::PointerMoved(Pos2::new(
                (w - RIGHT_RAIL_WIDTH) * 0.5,
                h * 0.5,
            )));
            wheel_input.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: Vec2::new(0.0, -180.0),
                modifiers: egui::Modifiers::NONE,
            });
            let _ = ctx.run(wheel_input, |ctx| app.render_ui(ctx));
            let _ = ctx.run(base_input(), |ctx| app.render_ui(ctx));

            if h <= 640.0 {
                assert!(
                    app.last_main_scroll_offset_y > 0.0,
                    "expected ActionPreview ScrollArea to scroll down on mouse wheel at {w}x{h}, got offset={}",
                    app.last_main_scroll_offset_y
                );
            }
        }
    }
}

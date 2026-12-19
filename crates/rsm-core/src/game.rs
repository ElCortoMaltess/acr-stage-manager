use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Result, RsmError};
use crate::pack::StageManifest;

pub const ACR_STEAM_APP_ID: &str = "3917090";
pub const ACR_PROCESS_NAMES: &[&str] = &["acr.exe", "acr-win64-shipping.exe"];
pub const PARKED_SUFFIX: &str = ".rsm-off";

const MENU_TABLE_MARKERS: &[&[u8]] = &[
    b"DT_Tracks",
    b"DT_Levels",
    b"DT_TracksLocations",
    b"DT_TracksVariants",
    b"DT_TracksTextures",
    b"DT_RallyWeekendCalendarPreset",
    b"DT_LoadingScreen",
    b"DT_Countries",
    b"DT_CountryFlags",
];

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct AppManifestInfo {
    pub appid: String,
    pub name: String,
    pub installdir: String,
    pub buildid: String,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct AcrInstall {
    pub steam_library: PathBuf,
    pub game_root: PathBuf,
    pub mods_dir: PathBuf,
    pub exe_path: PathBuf,
    pub build_id: String,
}

/// Extract quoted key-value pairs from a Valve VDF/ACF text file (simple line-oriented parser).
fn parse_vdf_kv_lines(content: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in content.lines() {
        let mut tokens = Vec::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut val = String::new();
                while let Some(ch) = chars.next() {
                    if ch == '\\' {
                        if let Some(next_ch) = chars.next() {
                            val.push(next_ch);
                        }
                    } else if ch == '"' {
                        break;
                    } else {
                        val.push(ch);
                    }
                }
                tokens.push(val);
            }
        }
        if tokens.len() == 2 {
            pairs.push((tokens[0].clone(), tokens[1].clone()));
        }
    }
    pairs
}

/// Parse Steam's `libraryfolders.vdf` and return all library root paths.
pub fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for (k, v) in parse_vdf_kv_lines(content) {
        if k.eq_ignore_ascii_case("path") && !v.is_empty() {
            let p = PathBuf::from(v);
            if !paths.contains(&p) {
                paths.push(p);
            }
        }
    }
    paths
}

/// Parse Steam's `appmanifest_<id>.acf` and extract `appid`, `name`, `installdir`, `buildid`.
pub fn parse_app_manifest_acf(content: &str) -> Option<AppManifestInfo> {
    let mut appid = None;
    let mut name = None;
    let mut installdir = None;
    let mut buildid = None;

    for (k, v) in parse_vdf_kv_lines(content) {
        match k.to_ascii_lowercase().as_str() {
            "appid" if appid.is_none() => appid = Some(v),
            "name" if name.is_none() => name = Some(v),
            "installdir" if installdir.is_none() => installdir = Some(v),
            "buildid" if buildid.is_none() => buildid = Some(v),
            _ => {}
        }
    }

    Some(AppManifestInfo {
        appid: appid?,
        name: name.unwrap_or_default(),
        installdir: installdir?,
        buildid: buildid?,
    })
}

/// Detect Assetto Corsa Rally (AppID 3917090) starting from a list of candidate Steam root directories.
pub fn detect_acr_install_from_steam_roots(steam_roots: &[PathBuf]) -> Option<AcrInstall> {
    let mut libraries: Vec<PathBuf> = Vec::new();
    for root in steam_roots {
        if !libraries.contains(root) {
            libraries.push(root.clone());
        }
        let vdf_path = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(content) = fs::read_to_string(&vdf_path) {
            for lib in parse_library_folders_vdf(&content) {
                if !libraries.contains(&lib) {
                    libraries.push(lib);
                }
            }
        }
    }

    let acf_name = format!("appmanifest_{ACR_STEAM_APP_ID}.acf");
    for lib in libraries {
        let acf_path = lib.join("steamapps").join(&acf_name);
        if let Ok(content) = fs::read_to_string(&acf_path) {
            if let Some(info) = parse_app_manifest_acf(&content) {
                if info.appid == ACR_STEAM_APP_ID {
                    let game_root = lib.join("steamapps").join("common").join(&info.installdir);
                    if game_root.exists() {
                        let mods_dir = game_root
                            .join("acr")
                            .join("Content")
                            .join("Paks")
                            .join("~mods");
                        let exe_path = game_root
                            .join("acr")
                            .join("Binaries")
                            .join("Win64")
                            .join("acr.exe");
                        return Some(AcrInstall {
                            steam_library: lib,
                            game_root,
                            mods_dir,
                            exe_path,
                            build_id: info.buildid,
                        });
                    }
                }
            }
        }
    }
    None
}

/// Read a `REG_SZ` string value from the Windows Registry via `advapi32::RegGetValueW`.
#[cfg(windows)]
fn read_windows_reg_sz(hkey: isize, subkey: &str, value_name: &str) -> Option<String> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    const RRF_RT_REG_SZ: u32 = 0x0000_0002;
    const ERROR_SUCCESS: i32 = 0;

    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(
            hkey: isize,
            lp_sub_key: *const u16,
            lp_value: *const u16,
            dw_flags: u32,
            pdw_type: *mut u32,
            pv_data: *mut c_void,
            pcb_data: *mut u32,
        ) -> i32;
    }

    let subkey_w: Vec<u16> = std::ffi::OsStr::new(subkey)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let value_w: Vec<u16> = std::ffi::OsStr::new(value_name)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let mut byte_len: u32 = 0;
    let status = unsafe {
        RegGetValueW(
            hkey,
            subkey_w.as_ptr(),
            value_w.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    if status != ERROR_SUCCESS || byte_len < 2 {
        return None;
    }

    let u16_len = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    let status2 = unsafe {
        RegGetValueW(
            hkey,
            subkey_w.as_ptr(),
            value_w.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut byte_len,
        )
    };
    if status2 != ERROR_SUCCESS {
        return None;
    }

    let nul_pos = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let raw = String::from_utf16_lossy(&buf[..nul_pos]);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        // Valve stores forward slashes in HKCU\Software\Valve\Steam\SteamPath; normalize to Windows separators.
        Some(trimmed.replace('/', "\\"))
    }
}

/// Query Windows Registry for installed Steam roots before falling back to default disk paths:
/// 1. `HKCU\Software\Valve\Steam\SteamPath`
/// 2. `HKLM\SOFTWARE\WOW6432Node\Valve\Steam\InstallPath`
/// 3. `HKLM\SOFTWARE\Valve\Steam\InstallPath`
#[cfg(windows)]
pub fn read_steam_roots_from_registry() -> Vec<PathBuf> {
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;

    let queries = [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
    ];

    let mut roots = Vec::new();
    for (hkey, subkey, val) in queries {
        if let Some(p) = read_windows_reg_sz(hkey, subkey, val) {
            push_unique_path(&mut roots, PathBuf::from(p));
        }
    }
    roots
}

#[cfg(not(windows))]
pub fn read_steam_roots_from_registry() -> Vec<PathBuf> {
    Vec::new()
}

fn push_unique_path(list: &mut Vec<PathBuf>, candidate: PathBuf) {
    let cand_norm = candidate
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase();
    let exists = list.iter().any(|p| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
            == cand_norm
    });
    if !exists {
        list.push(candidate);
    }
}

/// Auto-detect Assetto Corsa Rally on the local machine via Windows Registry Steam keys,
/// falling back to standard Steam installation paths.
pub fn detect_acr_install() -> Option<AcrInstall> {
    let mut roots = read_steam_roots_from_registry();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        push_unique_path(&mut roots, PathBuf::from(pf86).join("Steam"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        push_unique_path(&mut roots, PathBuf::from(pf).join("Steam"));
    }
    push_unique_path(&mut roots, PathBuf::from(r"C:\Steam"));
    detect_acr_install_from_steam_roots(&roots)
}

/// Probe whether Assetto Corsa Rally currently holds an open file handle on its executable
/// or base container via an exclusive-share read open (`share_mode(0)` -> `ERROR_SHARING_VIOLATION`).
#[cfg(windows)]
pub fn probe_acr_install_locked(install: &AcrInstall) -> Option<String> {
    use std::os::windows::fs::OpenOptionsExt;

    const ERROR_SHARING_VIOLATION: i32 = 32;

    let candidates = [
        install.exe_path.clone(),
        install
            .game_root
            .join("acr")
            .join("Binaries")
            .join("Win64")
            .join("acr-Win64-Shipping.exe"),
        install
            .game_root
            .join("acr")
            .join("Content")
            .join("Paks")
            .join("pakchunk0-Windows.utoc"),
    ];

    for cand in candidates {
        if !cand.is_file() {
            continue;
        }
        if let Err(err) = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&cand)
        {
            if err.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                let name = cand
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "acr.exe".to_string());
                return Some(name);
            }
        }
    }
    None
}

#[cfg(not(windows))]
pub fn probe_acr_install_locked(_install: &AcrInstall) -> Option<String> {
    None
}

/// Check if an Assetto Corsa Rally game executable is currently running without enumerating
/// system processes (uses top-level UnrealWindow title lookup + exclusive-share file probe).
#[cfg(windows)]
pub fn find_running_acr_process() -> Result<Option<String>> {
    use std::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn FindWindowExW(
            hwnd_parent: *mut c_void,
            hwnd_child_after: *mut c_void,
            lpsz_class: *const u16,
            lpsz_window: *const u16,
        ) -> *mut c_void;
        fn GetWindowTextW(hwnd: *mut c_void, lp_string: *mut u16, n_max_count: i32) -> i32;
    }

    let class_w: Vec<u16> = "UnrealWindow"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        let mut prev: *mut c_void = std::ptr::null_mut();
        loop {
            let hwnd = FindWindowExW(
                std::ptr::null_mut(),
                prev,
                class_w.as_ptr(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                break;
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                if title
                    .trim()
                    .to_ascii_lowercase()
                    .starts_with("assetto corsa rally")
                {
                    return Ok(Some("acr.exe".to_string()));
                }
            }
            prev = hwnd;
        }
    }

    if let Some(inst) = detect_acr_install() {
        if let Some(name) = probe_acr_install_locked(&inst) {
            return Ok(Some(name));
        }
    }

    Ok(None)
}

#[cfg(not(windows))]
pub fn find_running_acr_process() -> Result<Option<String>> {
    Ok(None)
}

/// Refuse write operations if the ACR game executable is currently running.
pub fn ensure_acr_not_running() -> Result<()> {
    if let Some(proc_name) = find_running_acr_process()? {
        return Err(RsmError::GameRunning(proc_name));
    }
    Ok(())
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct InstalledRsmStage {
    pub rally_id: String,
    pub stage_id: String,
    pub files: Vec<PathBuf>,
    pub metadata: Option<StageManifest>,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ForeignModEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub is_conflicting_registry: bool,
    pub conflict_reason: Option<String>,
}

/// Grouped view of a non-RSM stage pack or competing menu registry detected inside `~mods`
/// (either active `.pak/.utoc/.ucas` or non-destructively parked `.rsm-off`).
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct ForeignStagePack {
    /// Base container stem without `.pak/.utoc/.ucas` (or `.rsm-off`), e.g. `pakchunk99-SandoRegistry_2_P`.
    pub stem: String,
    /// Human-friendly display name inferred from the container stem.
    pub display_name: String,
    /// True if this pack carries menu/track DataTables that can be merged into RSM's registry.
    pub has_menu_tables: bool,
    /// True if currently parked with `.rsm-off` (disabled for UE5, files preserved on disk).
    pub is_parked: bool,
    /// True if this pack uses a `_2_P` (or higher numeric) priority suffix requiring `zz_rsm_registry_3_P`.
    pub requires_priority_3: bool,
    /// All files belonging to this foreign pack in `~mods`.
    pub files: Vec<PathBuf>,
    /// Path to the `.utoc` file (active or `.utoc.rsm-off`) when present.
    pub utoc_path: Option<PathBuf>,
    /// Optional classification reason.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ModsScanReport {
    pub rsm_stages: Vec<InstalledRsmStage>,
    pub rsm_registry_files: Vec<PathBuf>,
    pub legacy_es5_files: Vec<PathBuf>,
    /// Cooperative higher-priority ACR Daily merger files (e.g. `zz_acrdaily_stagelist_9_P.*`).
    /// Never blocks RSM installs and is never deleted by RSM.
    #[serde(default)]
    pub acr_daily_files: Vec<PathBuf>,
    pub foreign_mods: Vec<ForeignModEntry>,
    /// Grouped foreign stage packs & competing registries (both active and `.rsm-off` parked)
    /// for non-destructive co-management and pure-Rust DataTable merging.
    #[serde(default)]
    pub foreign_stage_packs: Vec<ForeignStagePack>,
    pub orphaned_temps: Vec<PathBuf>,
}

impl ModsScanReport {
    /// Returns `true` when ACR Daily's cooperative stage-list merger is installed in `~mods`.
    pub fn has_acr_daily(&self) -> bool {
        !self.acr_daily_files.is_empty()
    }

    /// Clear non-blocking informational message surfaced when ACR Daily is detected alongside RSM.
    pub fn acr_daily_notice(&self) -> Option<String> {
        if self.acr_daily_files.is_empty() {
            return None;
        }
        Some(
            "ACR Daily detected (zz_acrdaily_stagelist_9_P). RSM Stage Manager cooperates with ACR Daily — after installing, updating, or removing RSM stages, refresh/sync ACR Daily so its merged stage list picks up your changes."
                .to_string(),
        )
    }

    /// Returns active (non-parked) foreign stage packs that carry menu DataTables.
    pub fn active_foreign_registries(&self) -> Vec<&ForeignStagePack> {
        self.foreign_stage_packs
            .iter()
            .filter(|p| !p.is_parked && p.has_menu_tables)
            .collect()
    }
}

fn is_rsm_registry_stem(lower_stem: &str) -> bool {
    lower_stem == "zz_rsm_registry_p" || lower_stem == "zz_rsm_registry_3_p"
}

/// Parse `zz_rsm_<rally>_<stage>_P` stem into `(rally_id, stage_id)`.
fn parse_rsm_stage_stem(stem: &str) -> Option<(String, String)> {
    let lower = stem.to_ascii_lowercase();
    if is_rsm_registry_stem(&lower) {
        return None;
    }
    let rest = lower.strip_prefix("zz_rsm_")?;
    let body = rest.strip_suffix("_p")?;
    let (rally, stage) = body.split_once('_')?;
    if rally.is_empty() || stage.is_empty() {
        return None;
    }
    Some((rally.to_string(), stage.to_string()))
}

fn is_legacy_es5_file(lower_name: &str) -> bool {
    lower_name.starts_with("zz_aveyron_s_es5bozouls_p.")
        || lower_name.starts_with("zz_aveyron_registry_p.")
}

fn is_acr_daily_stagelist_stem(lower_stem: &str) -> bool {
    lower_stem == "zz_acrdaily_stagelist_9_p"
        || (lower_stem.starts_with("zz_acrdaily_stagelist") && lower_stem.ends_with("_p"))
}

fn is_known_foreign_stage_stem(lower_stem: &str) -> bool {
    lower_stem.starts_with("zz_acrxs_")
        || lower_stem.starts_with("pakchunk99-sando")
        || lower_stem.starts_with("pakchunk99-wrcg")
}

fn requires_priority_3_suffix(lower_stem: &str) -> bool {
    lower_stem.ends_with("_2_p") || lower_stem.contains("sandoregistry_2")
}

fn friendly_foreign_pack_name(stem: &str) -> String {
    let lower = stem.to_ascii_lowercase();
    if lower.contains("sandoregistry") {
        return format!("Sando Registry ({stem})");
    }
    if lower.starts_with("pakchunk99-sando") {
        return format!("Sando Stage Pack ({stem})");
    }
    if lower.contains("acrxs_registry") {
        return format!("ACR XS Registry ({stem})");
    }
    if lower.starts_with("zz_acrxs_") {
        return format!("ACR XS Stage ({stem})");
    }
    if lower.contains("wrcgtables") {
        return format!("WRCG Tables ({stem})");
    }
    if lower.starts_with("pakchunk99-wrcg") {
        return format!("WRCG Stage Pack ({stem})");
    }
    stem.to_string()
}

fn competing_registry_reason(lower_stem: &str) -> Option<&'static str> {
    if lower_stem.contains("acrxs_registry") {
        Some("competing menu registry mod (zz_acrxs_registry_P)")
    } else if lower_stem.contains("sandoregistry") {
        Some("competing menu registry mod (pakchunk99-SandoRegistry_2_P)")
    } else if lower_stem.contains("wrcgtables") {
        Some("competing menu registry mod (pakchunk99-WrcgTables_P)")
    } else if lower_stem.ends_with("_registry_p") || lower_stem.contains("registry") {
        Some("filename matches unknown registry pack")
    } else {
        None
    }
}

fn is_pak_family_ext(ext: &str) -> bool {
    matches!(ext, "pak" | "utoc" | "ucas")
}

/// Split a filename in `~mods` into `(base_stem, pak_ext, is_parked)` if it is an active
/// `.pak/.utoc/.ucas` OR a parked `.pak.rsm-off` / `.utoc.rsm-off` / `.ucas.rsm-off`.
fn split_pak_family_name(file_name: &str) -> Option<(String, String, bool)> {
    let lower = file_name.to_ascii_lowercase();
    let (effective_name, is_parked) = if let Some(stripped) = lower.strip_suffix(PARKED_SUFFIX) {
        let orig_len = stripped.len();
        (&file_name[..orig_len], true)
    } else {
        (file_name, false)
    };
    let eff_path = Path::new(effective_name);
    let ext = eff_path
        .extension()
        .and_then(|e| e.to_str())?
        .to_ascii_lowercase();
    if !is_pak_family_ext(&ext) {
        return None;
    }
    let stem = eff_path.file_stem().and_then(|s| s.to_str())?.to_string();
    if stem.is_empty() {
        return None;
    }
    Some((stem, ext, is_parked))
}

/// Fast read-only scan of a `.utoc` or `.pak` file for menu DataTable references.
fn file_contains_menu_table_markers(path: &Path) -> Option<&'static str> {
    const MAX_SCAN_BYTES: usize = 8 * 1024 * 1024;
    let Ok(mut file) = File::open(path) else {
        return None;
    };
    let mut buf = Vec::new();
    let _ = (&mut file).take(MAX_SCAN_BYTES as u64).read_to_end(&mut buf);
    for &marker in MENU_TABLE_MARKERS {
        if buf.windows(marker.len()).any(|w| w == marker) {
            return std::str::from_utf8(marker).ok();
        }
    }
    None
}

/// Scan `~mods` (read-only) to classify installed RSM stages, legacy ES5 packs, foreign mods,
/// co-managed foreign stage packs (active + `.rsm-off` parked), and orphaned temp files.
pub fn scan_mods_dir(mods_dir: &Path) -> Result<ModsScanReport> {
    let mut report = ModsScanReport::default();
    if !mods_dir.exists() {
        return Ok(report);
    }

    let mut stage_groups: BTreeMap<(String, String), (Vec<PathBuf>, Option<StageManifest>)> =
        BTreeMap::new();

    #[derive(Default)]
    struct ForeignGroupAccum {
        stem: String,
        files: Vec<PathBuf>,
        utoc_path: Option<PathBuf>,
        has_active: bool,
        has_parked: bool,
        has_menu_tables: bool,
        is_known_stage: bool,
        reason: Option<String>,
    }
    let mut foreign_groups: BTreeMap<String, ForeignGroupAccum> = BTreeMap::new();

    for entry_res in fs::read_dir(mods_dir)? {
        let entry = entry_res?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().into_owned();
        let lower_name = file_name.to_ascii_lowercase();

        if lower_name.contains(".rsm_tmp_") || lower_name.contains(".rsm_bak_") {
            report.orphaned_temps.push(path);
            continue;
        }

        if is_legacy_es5_file(&lower_name) {
            report.legacy_es5_files.push(path);
            continue;
        }

        // Optional per-stage metadata sidecar: zz_rsm_<rally>_<stage>_P.rsm.json
        if let Some(prefix) = lower_name.strip_suffix(".rsm.json") {
            if let Some((rally_id, stage_id)) = parse_rsm_stage_stem(prefix) {
                let parsed = fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<StageManifest>(&b).ok());
                let group = stage_groups.entry((rally_id, stage_id)).or_default();
                group.0.push(path);
                if parsed.is_some() {
                    group.1 = parsed;
                }
                continue;
            }
        }

        let Some((stem, ext, is_parked)) = split_pak_family_name(&file_name) else {
            continue;
        };
        let lower_stem = stem.to_ascii_lowercase();

        if !is_parked && is_rsm_registry_stem(&lower_stem) {
            report.rsm_registry_files.push(path);
            continue;
        }

        if !is_parked {
            if let Some((rally_id, stage_id)) = parse_rsm_stage_stem(&lower_stem) {
                stage_groups
                    .entry((rally_id, stage_id))
                    .or_default()
                    .0
                    .push(path);
                continue;
            }
        }

        // Cooperative higher-priority ACR Daily merger: inform user to refresh/sync, NEVER block or delete.
        if !is_parked && is_acr_daily_stagelist_stem(&lower_stem) {
            report.acr_daily_files.push(path);
            continue;
        }

        // Ignore parked RSM-owned files if someone manually renamed them
        if is_parked
            && (is_rsm_registry_stem(&lower_stem)
                || parse_rsm_stage_stem(&lower_stem).is_some()
                || is_acr_daily_stagelist_stem(&lower_stem))
        {
            continue;
        }

        // Foreign mod: check for competing registry by known/generic filename or by menu DataTable marker in .utoc/.pak
        let mut is_conflicting_registry = false;
        let mut conflict_reason = None;

        if let Some(reason) = competing_registry_reason(&lower_stem) {
            is_conflicting_registry = true;
            conflict_reason = Some(reason.to_string());
        } else if matches!(ext.as_str(), "utoc" | "pak") {
            if let Some(marker) = file_contains_menu_table_markers(&path) {
                is_conflicting_registry = true;
                conflict_reason = Some(format!("references menu DataTable '{marker}'"));
            }
        }

        let acc = foreign_groups.entry(lower_stem.clone()).or_default();
        if acc.stem.is_empty() {
            acc.stem = stem.clone();
        }
        acc.files.push(path.clone());
        if ext == "utoc" {
            acc.utoc_path = Some(path.clone());
        }
        if is_parked {
            acc.has_parked = true;
        } else {
            acc.has_active = true;
        }
        if is_known_foreign_stage_stem(&lower_stem) {
            acc.is_known_stage = true;
        }
        if is_conflicting_registry {
            acc.has_menu_tables = true;
            if acc.reason.is_none() {
                acc.reason = conflict_reason.clone();
            }
        }

        if !is_parked {
            report.foreign_mods.push(ForeignModEntry {
                path,
                file_name,
                is_conflicting_registry,
                conflict_reason,
            });
        }
    }

    for (lower_stem, mut acc) in foreign_groups {
        // Surface in `foreign_stage_packs` if it carries track/menu DataTables OR matches a known stage maker family
        // OR was explicitly parked via `.rsm-off`.
        if acc.has_menu_tables || acc.is_known_stage || acc.has_parked {
            acc.files.sort();
            let is_parked = acc.has_parked && !acc.has_active;
            report.foreign_stage_packs.push(ForeignStagePack {
                display_name: friendly_foreign_pack_name(&acc.stem),
                requires_priority_3: requires_priority_3_suffix(&lower_stem),
                stem: acc.stem,
                has_menu_tables: acc.has_menu_tables,
                is_parked,
                files: acc.files,
                utoc_path: acc.utoc_path,
                reason: acc.reason,
            });
        }
    }

    for ((rally_id, stage_id), (mut files, metadata)) in stage_groups {
        files.sort();
        report.rsm_stages.push(InstalledRsmStage {
            rally_id,
            stage_id,
            files,
            metadata,
        });
    }
    report.rsm_registry_files.sort();
    report.legacy_es5_files.sort();
    report.acr_daily_files.sort();
    report
        .foreign_mods
        .sort_by(|a, b| a.file_name.cmp(&b.file_name));
    report
        .foreign_stage_packs
        .sort_by(|a, b| a.stem.to_ascii_lowercase().cmp(&b.stem.to_ascii_lowercase()));
    report.orphaned_temps.sort();

    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn parses_steam_vdf_and_acf() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path"      "G:\\SteamLibrary"
    }
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(
            libs,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"G:\SteamLibrary"),
            ]
        );

        let acf = r#"
"AppState"
{
    "appid"         "3917090"
    "name"          "Assetto Corsa Rally"
    "installdir"    "Assetto Corsa Rally"
    "buildid"       "26756580"
}
"#;
        let info = parse_app_manifest_acf(acf).unwrap();
        assert_eq!(info.appid, "3917090");
        assert_eq!(info.installdir, "Assetto Corsa Rally");
        assert_eq!(info.buildid, "26756580");
    }

    #[test]
    fn scans_mods_dir_and_classifies_all_categories() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path();

        // New-scheme RSM stage
        fs::write(mods.join("zz_rsm_aveyron_es5bozouls_P.pak"), b"pak").unwrap();
        fs::write(mods.join("zz_rsm_aveyron_es5bozouls_P.utoc"), b"utoc").unwrap();
        fs::write(mods.join("zz_rsm_aveyron_es5bozouls_P.ucas"), b"ucas").unwrap();

        // RSM registry
        fs::write(mods.join("zz_rsm_registry_P.utoc"), b"reg").unwrap();

        // Legacy ES5
        fs::write(mods.join("zz_aveyron_s_es5bozouls_P.pak"), b"legacy").unwrap();
        fs::write(mods.join("zz_aveyron_registry_P.utoc"), b"legacy_reg").unwrap();

        // Foreign benign mod
        fs::write(mods.join("custom_livery_P.pak"), b"car_skin_only").unwrap();

        // Foreign conflicting registry (by name)
        fs::write(mods.join("zz_other_registry_P.utoc"), b"other").unwrap();

        // Foreign conflicting mod (by DT_Tracks marker inside .utoc)
        fs::write(
            mods.join("oxmod_tracks_P.utoc"),
            b"\x00\x01/Game/Data/Database/Main/TrackSelection/DT_Tracks\x00",
        )
        .unwrap();

        // Orphaned temp
        fs::write(mods.join("zz_rsm_registry_P.utoc.rsm_tmp_abc"), b"tmp").unwrap();

        let report = scan_mods_dir(mods).unwrap();
        assert_eq!(report.rsm_stages.len(), 1);
        assert_eq!(report.rsm_stages[0].rally_id, "aveyron");
        assert_eq!(report.rsm_stages[0].stage_id, "es5bozouls");
        assert_eq!(report.rsm_stages[0].files.len(), 3);

        assert_eq!(report.rsm_registry_files.len(), 1);
        assert_eq!(report.legacy_es5_files.len(), 2);
        assert_eq!(report.orphaned_temps.len(), 1);

        assert_eq!(report.foreign_mods.len(), 3);
        let benign = report
            .foreign_mods
            .iter()
            .find(|m| m.file_name == "custom_livery_P.pak")
            .unwrap();
        assert!(!benign.is_conflicting_registry);

        let by_name = report
            .foreign_mods
            .iter()
            .find(|m| m.file_name == "zz_other_registry_P.utoc")
            .unwrap();
        assert!(by_name.is_conflicting_registry);

        let by_marker = report
            .foreign_mods
            .iter()
            .find(|m| m.file_name == "oxmod_tracks_P.utoc")
            .unwrap();
        assert!(by_marker.is_conflicting_registry);
    }

    #[test]
    fn running_process_check_executes_cleanly() {
        // Verify the Win32 snapshot call succeeds cleanly whether ACR is currently open or closed.
        let running = find_running_acr_process().expect("process scan must succeed");
        if let Some(name) = running {
            assert!(
                ACR_PROCESS_NAMES
                    .iter()
                    .any(|&target| name.eq_ignore_ascii_case(target)),
                "unexpected matched process name: {name}"
            );
        }
    }

    #[test]
    fn acr_daily_is_cooperative_while_competing_registries_are_flagged() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path();

        // Cooperative ACR Daily higher-priority merger (even when containing DT_Tracks markers!)
        fs::write(mods.join("zz_acrdaily_stagelist_9_P.pak"), b"pak").unwrap();
        fs::write(
            mods.join("zz_acrdaily_stagelist_9_P.utoc"),
            b"DT_Tracks\x00DT_RallyWeekendCalendarPreset",
        )
        .unwrap();
        fs::write(mods.join("zz_acrdaily_stagelist_9_P.ucas"), b"ucas").unwrap();

        // Three known competing registries
        fs::write(mods.join("zz_acrxs_registry_P.utoc"), b"acrxs").unwrap();
        fs::write(mods.join("pakchunk99-SandoRegistry_2_P.utoc"), b"sando").unwrap();
        fs::write(mods.join("pakchunk99-WrcgTables_P.utoc"), b"wrcg").unwrap();

        let report = scan_mods_dir(mods).unwrap();
        assert!(report.has_acr_daily());
        assert_eq!(report.acr_daily_files.len(), 3);
        let notice = report
            .acr_daily_notice()
            .expect("ACR Daily notice must be surfaced");
        assert!(notice.contains("zz_acrdaily_stagelist_9_P"));
        assert!(notice.to_ascii_lowercase().contains("refresh"));

        // ACR Daily must NOT appear in foreign_mods or conflicting registries
        assert!(!report
            .foreign_mods
            .iter()
            .any(|m| m.file_name.contains("acrdaily")));

        // All 3 competing registries MUST be flagged as conflicting
        for name in [
            "zz_acrxs_registry_P.utoc",
            "pakchunk99-SandoRegistry_2_P.utoc",
            "pakchunk99-WrcgTables_P.utoc",
        ] {
            let entry = report
                .foreign_mods
                .iter()
                .find(|m| m.file_name == name)
                .unwrap_or_else(|| panic!("expected competing registry {name}"));
            assert!(
                entry.is_conflicting_registry,
                "{name} must be flagged as conflicting"
            );
            assert!(entry.conflict_reason.is_some());
        }
    }

    #[test]
    fn windows_registry_steam_lookup_normalizes_and_runs_cleanly() {
        let roots = read_steam_roots_from_registry();
        for r in &roots {
            assert!(
                !r.to_string_lossy().contains('/'),
                "registry Steam path should normalize forward slashes: {}",
                r.display()
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn probe_acr_install_locked_detects_open_handle() {
        let tmp = TempDir::new().unwrap();
        let game_root = tmp.path().to_path_buf();
        let exe_dir = game_root.join("acr").join("Binaries").join("Win64");
        fs::create_dir_all(&exe_dir).unwrap();
        let exe_path = exe_dir.join("acr.exe");
        fs::write(&exe_path, b"dummy acr executable").unwrap();

        let install = AcrInstall {
            steam_library: game_root.clone(),
            game_root: game_root.clone(),
            mods_dir: game_root.join("acr").join("Content").join("Paks").join("~mods"),
            exe_path: exe_path.clone(),
            build_id: "0".to_string(),
        };

        assert_eq!(probe_acr_install_locked(&install), None);

        let held = File::open(&exe_path).unwrap();
        assert_eq!(
            probe_acr_install_locked(&install).as_deref(),
            Some("acr.exe")
        );

        drop(held);
        assert_eq!(probe_acr_install_locked(&install), None);
    }
}

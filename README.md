# ACR Stage Manager

Open-source desktop stage installer, pack validator, and pure-Rust Unreal Engine 5.6 Zen IoStore registry merger for **Assetto Corsa Rally (ACR)**.

**Repository:** [https://github.com/ElCortoMaltess/acr-stage-manager](https://github.com/ElCortoMaltess/acr-stage-manager)  
**License:** MIT

---

## What It Does

- **For players:** Drag and drop `.rsmstage` files onto `rsm-manager.exe` (a single portable Windows executable) to install, update, or cleanly remove multiple custom rally stages without manually juggling `~mods` files. Includes automatic Steam ACR detection, live game-running lock, atomic crash-recovery journaling, SHA-256 verification, `.utoc`/`.ucas` sandbox checks, and clean uninstallation that restores `~mods` when the last stage is removed.
- **For modders:** Package custom ACR stages with `rsm-packer` into self-contained, validated `.rsmstage` archives so your stages coexist cleanly with every other custom rally stage and with stock ACR locations.

---

## Why This Exists: Solving the ACR `~mods` Menu Conflict

In Assetto Corsa Rally, custom stages installed directly into `acr\Content\Paks\~mods` collide whenever two mods override the same **7 stock menu DataTables** inside `pakchunk1-Windows`:

1. `Data/Database/Main/Common/DT_Levels`
2. `Data/Database/Main/TrackSelection/DT_Tracks`
3. `Data/Database/Main/TrackSelection/DT_TracksVariants`
4. `Data/Database/Main/TrackSelection/DT_TracksLocations`
5. `Data/Database/Main/TrackSelection/DT_TracksTextures`
6. `Data/Database/Main/TrackSelection/DT_TracksLocationsLogos`
7. `Data/Database/Main/TrackSelection/DT_TracksLocationsBackgrounds`

*(Plus two companion tables also merged automatically for full rally-weekend and loading-screen support: `DT_RallyWeekendCalendarPreset` and `DT_LoadingScreen` — 9 tables total.)*

Because Unreal Engine mounts only the highest-priority override for each DataTable asset, dropping two monolithic stage mods into `~mods` causes one stage's menu entries to hide the other.

**How ACR Stage Manager solves it:**
1. **Isolated stage payload packs:** Each stage ships only its own cooked level, assets, and UI textures under its own namespace (`/Game/RSM/<RallyId>/<StageId>/...`) inside `zz_rsm_<rally_id>_<stage_id>_P.{pak,utoc,ucas}`, with **zero** stock DataTable overrides.
2. **Single deterministic merged registry:** Whenever you install, update, or remove a stage, `rsm-registry` reads the stock DataTables directly from your local `pakchunk1-Windows.{utoc,ucas}` in pure Rust and writes one clean merged registry (`zz_rsm_registry_P.{pak,utoc,ucas}`) combining all installed stages across all rallies.

---

## Call to ACR Modders

Version **v0.1.1** uses `RSM` / `.rsmstage` naming inherited from the original Rally Studio Maker workflow.

This repository is intentionally open-source under the **MIT license** so the ACR modding community does not end up fragmented across incompatible installers. We would love to collaborate with other ACR stage makers and tool authors to standardize on a **community-neutral pack format and namespace** (for example `.acrstage` and a neutral `/Game/CustomStages/...` or community prefix) for **v1.0**.

Issues, spec proposals, and pull requests are welcome at [https://github.com/ElCortoMaltess/acr-stage-manager](https://github.com/ElCortoMaltess/acr-stage-manager).  
See also [`docs/ACR_DAILY_PR_DRAFT.md`](docs/ACR_DAILY_PR_DRAFT.md) for interoperability notes with `acr-daily`.

---

## For Modders: How to Pack Your Stage

Follow these four steps to package any custom Assetto Corsa Rally stage into a `.rsmstage` archive that installs cleanly alongside other stages.

### 1. UE Packaging Rules

- **Identifiers:** Pick a lowercase alphanumeric `<rally_id>` and `<stage_id>` matching `^[a-z0-9]{2,32}$` (e.g. `rally_id = "causses"`, `stage_id = "shakedown"`).
- **Content isolation:** Cook **all** stage assets (level `.umap`, meshes, materials, foliage, and UI textures) strictly under `/Game/RSM/<RallyId>/<StageId>/...` (for example `/Game/RSM/causses/shakedown/...`).
- **Cooked triplet naming:** Name your cooked UE 5.6 IoStore triplet `zz_rsm_<rally_id>_<stage_id>_P.{pak,utoc,ucas}`.
- **Do NOT ship stock menu DataTables:** Never include any of the 7 stock menu DataTables under `/Data/Database/Main/...` (or `DT_RallyWeekendCalendarPreset` / `DT_LoadingScreen`) in your stage pack. The `.utoc` sandbox validator intentionally rejects packs that try to overwrite stock game assets.

### 2. Required Inputs

Prepare these three inputs in a working directory:

1. **Cooked triplet:** `zz_rsm_<rally_id>_<stage_id>_P.pak`, `.utoc`, and `.ucas` (UE 5.6 IoStore container).
2. **Preview images:** 1 to 3 `.png` / `.jpg` / `.jpeg` / `.webp` screenshots (e.g. `01_cover.png`) displayed in the Stage Manager.
3. **`menu_card.json`:** Declarative metadata describing the rows `rsm-registry` will inject into ACR's menu DataTables. Minimal working example:

```json
{
  "format_version": 1,
  "surface": "gravel",
  "level": {
    "row_name": "RsmTdcCausses917",
    "template_row": "WelesS4HafrenSouth",
    "package_path": "/Game/RSM/causses/shakedown/RsmTdcCausses917",
    "asset_name": "RsmTdcCausses917"
  },
  "location": {
    "row_name": "Tdc",
    "template_row": "Alsace",
    "surface": "gravel",
    "name": "Terre des Causses",
    "history_and_trivia": "Causse gravel stage.",
    "logo": {
      "row_name": "Tdc",
      "template_row": "Alsace",
      "package_path": "/Game/RSM/Tdc/Causses917/UI/T_RallyTdc",
      "asset_name": "T_RallyTdc"
    },
    "background": {
      "row_name": "Tdc",
      "template_row": "Alsace",
      "package_path": "/Game/RSM/Tdc/Causses917/UI/T_TdcRally",
      "asset_name": "T_TdcRally"
    }
  },
  "track": {
    "row_name": "RsmTdcCausses917",
    "template_row": "WalesS4HafrenSouth",
    "name": "Shakedown Villeneuve",
    "map_texture_row": "RsmTdcCausses917Track",
    "track_image_row": "RsmTdcCausses917Background",
    "lobby_track_image_row": "RsmTdcCausses917Background"
  },
  "variants": [
    {
      "row_name": "RsmTdcCausses917FullForward",
      "template_row": "WelesS4HafrenSouthFullForward",
      "surface_template_row": "WelesS4HafrenSouthFullForward",
      "surface": "gravel",
      "name": "Shakedown",
      "stage_name": "Shakedown Villeneuve",
      "length_km": 2.06,
      "average_road_width_m": 4.4,
      "elevation_min_m": 371.0,
      "elevation_max_m": 412.0,
      "elevation_start_m": 411.5,
      "start_lat": 44.4358,
      "start_lon": 2.0508,
      "sectors_km": [0.684, 0.687, 0.687],
      "variant_image_row": "RsmTdcCausses917FullForward_VariantImage",
      "lobby_variant_image_row": "RsmTdcCausses917FullForward_Lobby",
      "map_small_row": "RsmTdcCausses917FullForward_VariantMap",
      "elevation_map_row": "RsmTdcCausses917FullForward_Elevation"
    }
  ],
  "tracks_textures": [
    { "row_name": "RsmTdcCausses917Track", "template_row": "HafrenSouthTrack", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMap", "asset_name": "T_Causses917StageMap" },
    { "row_name": "RsmTdcCausses917Background", "template_row": "HafrenSouthBackground", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBackdrop", "asset_name": "T_Causses917StageBackdrop" },
    { "row_name": "RsmTdcCausses917FullForward_VariantImage", "template_row": "Wales_Severn", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageBanner", "asset_name": "T_Causses917StageBanner" },
    { "row_name": "RsmTdcCausses917FullForward_Lobby", "template_row": "Afon_Lobby", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageLobby", "asset_name": "T_Causses917StageLobby" },
    { "row_name": "RsmTdcCausses917FullForward_VariantMap", "template_row": "HafrenSouthFullForward_VariantMap", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageMapSmall", "asset_name": "T_Causses917StageMapSmall" },
    { "row_name": "RsmTdcCausses917FullForward_Elevation", "template_row": "HafrenSouthFullForward_Elevation", "package_path": "/Game/RSM/Tdc/Causses917/UI/T_Causses917StageElevation", "asset_name": "T_Causses917StageElevation" }
  ]
}
```

> **Note:** `level.row_name` and `track.row_name` must match your UE world asset name and be unique across stages. Stages belonging to the same rally share the same `location.row_name` and are grouped automatically under that rally in ACR's menu. For tarmac stages, use `"surface": "tarmac"` and `"surface_template_row": "AlsaceS2MunsterFullForward"`.

### 3. Pack with `rsm-packer`

Build `rsm-packer` from source (`cargo build --release -p rsm-packer`) and run:

**Quick local test pack (`--draft` — no menu-art contact sheet required):**

```powershell
.\target\release\rsm-packer.exe pack `
  --output causses_shakedown.rsmstage `
  --rally-id causses `
  --stage-id shakedown `
  --rally-name "Terre des Causses" `
  --stage-name "Shakedown Villeneuve" `
  --build-number b1-20261202-1500 `
  --display-label "0.1" `
  --rsm-version 0.1.1 `
  --game-build-id 26756580 `
  --maker-name "Your Modder Name" `
  --maker-url "https://example.com/your-page" `
  --menu-card .\menu_card.json `
  --pak .\zz_rsm_causses_shakedown_P.pak `
  --pak .\zz_rsm_causses_shakedown_P.utoc `
  --pak .\zz_rsm_causses_shakedown_P.ucas `
  --media .\01_cover.png `
  --draft
```

**Public release pack (`--release`, default):**

Release builds include a `menu_art_approval.json` + `contact_sheet_menu_art.jpg` inside `--ui-art-dir` (or passed via `--approval` and `--contact-sheet`):

```powershell
.\target\release\rsm-packer.exe pack `
  --output causses_shakedown.rsmstage `
  --rally-id causses `
  --stage-id shakedown `
  --rally-name "Terre des Causses" `
  --stage-name "Shakedown Villeneuve" `
  --build-number b1-20261202-1500 `
  --display-label "1.0" `
  --rsm-version 0.1.1 `
  --game-build-id 26756580 `
  --maker-name "Your Modder Name" `
  --menu-card .\menu_card.json `
  --pak .\zz_rsm_causses_shakedown_P.pak `
  --pak .\zz_rsm_causses_shakedown_P.utoc `
  --pak .\zz_rsm_causses_shakedown_P.ucas `
  --media .\01_cover.png `
  --release `
  --ui-art-dir .\ui_art
```

*(Optional Ed25519 signing: generate a keypair with `rsm-packer keygen --out .\keys` and sign a release archive with `rsm-packer sign --key .\keys\rsm_signing.key --signer "Your Name" causses_shakedown.rsmstage`.)*

### 4. Validate & Test Locally Before Publishing on OverTake

1. **CLI validation** (runs the full ZIP64 STORE, SHA-256, `.utoc` sandbox, and `.ucas` Zen NameMap security checks):
   ```powershell
   .\target\release\rsm-packer.exe validate .\causses_shakedown.rsmstage
   ```
2. **In-app test:** Close Assetto Corsa Rally, launch `rsm-manager.exe`, and drag-and-drop your `.rsmstage` file onto the window. Review the Action Preview, click **INSTALL**, and launch ACR Free Practice to confirm your rally/stage card, preview art, and drivable level load alongside stock locations and any other installed custom stages.
3. **Clean uninstall check:** Close ACR, click **REMOVE** in `rsm-manager.exe`, and confirm `~mods` is cleanly restored.

For the complete archive contract, JSON schemas, and validation rules, see [`docs/STAGE_PACK_SPEC.md`](docs/STAGE_PACK_SPEC.md).

---

## Workspace Crate Layout

| Crate | Purpose |
|---|---|
| `crates/rsm-core` | `.rsmstage` ZIP64 STORE packager & validator, `.utoc`/`.ucas` sandbox checks, Ed25519 signing & TrustCatalog verification, Steam ACR detection, live game lock, crash-safe atomic journal, and `StageManager` engine. |
| `crates/rsm-registry` | Pure-Rust UE 5.6 Zen IoStore (`.utoc`/`.ucas`/`.pak`) reader & writer, Oodle decompression (`oozextract`), unversioned `UDataTable` parser/serializer, and 9-table deterministic registry merger. |
| `crates/rsm-packer` | CLI (`rsm-packer`) for modders to `pack`, `validate`, `keygen`, `sign`, and `catalog-sign` stage packs. |
| `crates/rsm-manager` | Native Windows desktop GUI (`rsm-manager`) built with `egui` / `eframe`. |

---

## Building from Source

### Prerequisites
- **Rust toolchain** (stable, edition 2021) — install via [rustup.rs](https://rustup.rs/).
- **Windows 10/11 (x64)** with the MSVC toolchain (`x86_64-pc-windows-msvc`). Windows SDK `rc.exe` is auto-detected if present to embed the app icon and `VERSIONINFO` metadata.

### Build & Test

```powershell
# Run full workspace unit and integration tests
cargo test

# Build optimized release binaries
cargo build --release
```

Outputs:
- `target\release\rsm-manager.exe` — portable desktop GUI
- `target\release\rsm-packer.exe` — CLI stage packer & validator

### Runtime Prerequisites (External Tools)

- **Standard pre-cooked `.rsmstage` packs:** **Zero external tools required.** `rsm-manager.exe` is completely standalone — it reads stock ACR DataTables directly from your local game install and builds `zz_rsm_registry_P.{pak,utoc,ucas}` in pure Rust.
- **Clean-room `pack_kind: "recipe"` packs (optional):** Only if a pack explicitly declares `requires_retoc` / `requires_usmap` does the manager look for user-supplied `retoc.exe` and a locally dumped ACR `Mappings.usmap` in `%APPDATA%\RSM_StageManager\tools\`, `<exe_dir>\tools\`, `PATH`, or via `RSM_RETOC_PATH` / `RSM_USMAP_PATH`. Neither third-party tools nor game-extracted `.usmap` files are bundled in this repository.

---

## License & Credits

- Licensed under the [MIT License](LICENSE).
- Created by **El Corto Maltese** (Rally Studio Maker).
- Built with open-source Rust crates including `egui` / `eframe`, `oozextract`, `ed25519-dalek`, `blake3`, `sha2`, `zip`, `clap`, `serde`, and `image`.
- Embedded UI typography uses **Archivo** and **Azeret Mono** (SIL Open Font License 1.1).

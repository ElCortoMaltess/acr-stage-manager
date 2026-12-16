# STAGE_PACK_SPEC.md — `.rsmstage` Format v1

Last Updated: 2026-12-01  
Status: Normative Specification (`format_version: 1`)

---

## 1. Container Format

- **File extension:** `.rsmstage`
- **Archive format:** **ZIP64** (APPNOTE 6.3+, ZIP64 extended information enabled for entries and archives > 4 GiB; real ACR stages such as ES5 are ~7.4–7.5 GB).
- **Compression method:** **STORE (`0`, uncompressed)** for **every** entry in the archive. Any compressed entry (Deflate, Zstd, etc.) MUST be rejected.
  - **Why STORE:**
    1. `.ucas` files are already Unreal Zen-cooked / Oodle-compressed; re-compressing saves ~0% while wasting minutes of CPU.
    2. Enables **single-pass streaming SHA-256 verification** directly from the archive without unpacking a second 7.5 GB temporary copy (no double disk space).
    3. Enables **HTTP `Range` byte-range resume** in Phase 2 downloads and fast Central Directory inspection (`manifest.json` + `media/*`) without downloading the entire pack.
- **Encoding & paths:** UTF-8 filename flag (General Purpose Bit 11) set; forward slashes `/` only; no leading `/`; no duplicate entry names; no encryption; no symbolic links.
- **Recommended entry order:** `manifest.json`, `menu_card.json`, `media/*`, then `stage/*.pak`, `stage/*.utoc`, `stage/*.ucas` (keeps small metadata contiguous at the start of the archive).

---

## 2. Exact Directory Layout

```text
<pack>.rsmstage  (ZIP64, STORE)
├── manifest.json
├── menu_card.json
├── stage/
│   ├── zz_rsm_<rally>_<stage>_P.pak
│   ├── zz_rsm_<rally>_<stage>_P.utoc
│   └── zz_rsm_<rally>_<stage>_P.ucas
└── media/
    ├── 01_cover.jpg         # Required: 1 to 3 PNG/JPG preview images
    ├── 02_road.jpg          # Optional
    └── 03_detail.png        # Optional
```

### Naming & UE Package Isolation Rules
1. `<rally>` (`rally_id`) and `<stage>` (`stage_id`) MUST match `^[a-z0-9]{2,32}$` (lowercase ASCII alphanumeric only, no spaces, no underscores, so `zz_rsm_<rally>_<stage>_P` parses unambiguously).
2. All Unreal cooked assets inside the `stage/` triplet MUST live under `/Game/RSM/<RallyId>/<StageId>/...`, **including** the stage's own grass, materials, trees, props, and **all stage & location UI textures** (`DT_TracksTextures`, `DT_TracksLocationsLogos`, `DT_TracksLocationsBackgrounds`).
3. A `.rsmstage` pack MUST NOT contain any of the 7 stock menu DataTables (`/Data/Database/Main/...`) and MUST have **0** Zen package ID overlaps with stock `pakchunk*` or any other RSM stage pack. Only the Stage Manager builds the single merged `zz_rsm_registry_P`.

---

## 3. Version Model & Privacy Rule

Every stage pack carries three distinct version fields in `manifest.json`:

1. **`build_number`** *(required — ordering key)*: Automatic RSM per-stage build counter + UTC date and time: `b<counter>-<YYYYMMDD>-<HHMM>` (e.g. `b18-20261201-2015`).
   - **Ordering rule:** Parse integer `<counter>` first (`18 > 17`); if equal, compare `<YYYYMMDD>-<HHMM>` lexicographically.
2. **`build_id`** *(required — identity & integrity key)*: Full 64-character lowercase hex SHA-256 digest of the canonical file list (computed per §4.1).
   - Used for exact `"same build"` equality checks and download/install integrity verification.
   - Displayed in the UI as the first **8–10 hex characters** (e.g. `a3f9c012e4`).
3. **`display_label`** *(optional — human label only)*: Optional string typed by the maker (e.g. `"1.0"`, `"1.0-beta"`). Shown to players only; **NEVER** used for version comparison or ordering.

**Privacy / Anti-DRM Rule:** A `.rsmstage` pack MUST NOT contain any per-user serial, buyer email, Steam ID, machine fingerprint, or player identifier anywhere in `manifest.json`, `menu_card.json`, ZIP comments, or stage files.

---

## 4. `manifest.json` Specification

### 4.1 Canonical `build_id` Computation Rule
`build_id` is deterministic and verifiable from `files[]` without referencing `manifest.json` itself:

1. Take every entry in `manifest.files[]` (which MUST cover every file in the archive **except** `manifest.json`).
2. Sort entries lexicographically by `path` in UTF-8 byte order (ASCII code point order).
3. For each entry, emit one UTF-8 line with LF (`\n`) termination and **two ASCII spaces** between fields:
   ```text
   <sha256_lowercase_hex>  <size_bytes_decimal>  <path>\n
   ```
4. Compute the SHA-256 of the concatenated UTF-8 bytes and encode as 64 lowercase hex characters. That value MUST equal `manifest.build_id`.

### 4.2 JSON Schema (Draft 2020-12)

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://rallystudiomaker.com/schemas/rsmstage-manifest-v1.json",
  "title": "RSM Stage Pack Manifest v1",
  "type": "object",
  "required": [
    "format_version",
    "stage_id",
    "rally_id",
    "stage_name",
    "rally_name",
    "build_number",
    "build_id",
    "rsm_version",
    "game_build_id",
    "maker_name",
    "files"
  ],
  "properties": {
    "format_version": { "type": "integer", "const": 1 },
    "stage_id": { "type": "string", "pattern": "^[a-z0-9]{2,32}$" },
    "rally_id": { "type": "string", "pattern": "^[a-z0-9]{2,32}$" },
    "stage_name": { "type": "string", "minLength": 1, "maxLength": 120 },
    "rally_name": { "type": "string", "minLength": 1, "maxLength": 120 },
    "build_number": { "type": "string", "pattern": "^b[1-9][0-9]*-[0-9]{8}-[0-9]{4}$" },
    "build_id": { "type": "string", "pattern": "^[0-9a-f]{64}$" },
    "display_label": { "type": "string", "minLength": 1, "maxLength": 32 },
    "rsm_version": { "type": "string", "minLength": 1, "maxLength": 32 },
    "game_build_id": { "type": "string", "pattern": "^[0-9]{1,16}$" },
    "maker_name": { "type": "string", "minLength": 1, "maxLength": 80 },
    "maker_url": {
      "type": "string",
      "format": "uri",
      "pattern": "^https://[^\\s@]+$",
      "maxLength": 256
    },
    "summary": { "type": "string", "maxLength": 500 },
    "legacy_replaces": {
      "type": "array",
      "items": { "type": "string", "pattern": "^zz_[a-z0-9_]+_P$" },
      "maxItems": 8,
      "uniqueItems": true
    },
    "files": {
      "type": "array",
      "minItems": 5,
      "maxItems": 7,
      "items": {
        "type": "object",
        "required": ["path", "size", "sha256"],
        "properties": {
          "path": { "type": "string", "minLength": 1, "maxLength": 200 },
          "size": { "type": "integer", "minimum": 0 },
          "sha256": { "type": "string", "pattern": "^[0-9a-f]{64}$" }
        }
      }
    }
  }
}
```

### 4.3 Example `manifest.json`

```json
{
  "format_version": 1,
  "stage_id": "es5bozouls",
  "rally_id": "rivesdolt",
  "stage_name": "ES5 Bozouls - Bessuejouls",
  "rally_name": "Rives d’Olt",
  "build_number": "b18-20261201-2015",
  "build_id": "8f3c2d1a9b04e71c5a8d2e6f0b4a9c3d1e7f8a2b4c6d0e1f2a3b4c5d6e7f8a90",
  "display_label": "1.0",
  "rsm_version": "0.9.4",
  "game_build_id": "26756580",
  "maker_name": "El Corto Maltese",
  "maker_url": "https://ko-fi.com/cortomaltess",
  "summary": "10.3 km narrow tarmac stage across the limestone plateaus and canyons of northern Aveyron.",
  "legacy_replaces": [
    "zz_aveyron_s_es5bozouls_P",
    "zz_aveyron_registry_P"
  ],
  "files": [
    {
      "path": "media/01_cover.jpg",
      "size": 412890,
      "sha256": "1111111111111111111111111111111111111111111111111111111111111111"
    },
    {
      "path": "menu_card.json",
      "size": 2480,
      "sha256": "2222222222222222222222222222222222222222222222222222222222222222"
    },
    {
      "path": "stage/zz_rsm_rivesdolt_es5bozouls_P.pak",
      "size": 347,
      "sha256": "3333333333333333333333333333333333333333333333333333333333333333"
    },
    {
      "path": "stage/zz_rsm_rivesdolt_es5bozouls_P.ucas",
      "size": 7433638051,
      "sha256": "4444444444444444444444444444444444444444444444444444444444444444"
    },
    {
      "path": "stage/zz_rsm_rivesdolt_es5bozouls_P.utoc",
      "size": 1945600,
      "sha256": "5555555555555555555555555555555555555555555555555555555555555555"
    }
  ]
}
```

---

## 5. `menu_card.json` Specification

`menu_card.json` supplies the declarative menu fragment that the Stage Manager merges into the **7 stock ACR DataTables** (read from the user's own base `pakchunk*`) when building the single merged `zz_rsm_registry_P`:

1. `Common/DT_Levels`
2. `TrackSelection/DT_Tracks`
3. `TrackSelection/DT_TracksVariants`
4. `TrackSelection/DT_TracksLocations`
5. `TrackSelection/DT_TracksTextures`
6. `TrackSelection/DT_TracksLocationsLogos`
7. `TrackSelection/DT_TracksLocationsBackgrounds`

### Structural Rules (from `MULTISTAGE_STUDY.md`)
- **`DT_Tracks` row name MUST equal the UE world name** (e.g. `RivesDOltEs5Bozouls`), and MUST be globally unique across all rallies and makers (`<LocationRow><StagePascal>`).
- **`DT_TracksLocations` row name** MUST be rally-unique (e.g. `RivesDOlt`, never a generic region like `Aveyron`). When two installed stages share the same `location.row_name`, the registry builder merges their `track.row_name` entries into that single `DT_TracksLocations.Tracks` array in deterministic order.
- **UI textures live inside the stage pack:** Every `package_path` in `tracks_textures`, `location_logo`, and `location_background` MUST reside under `/Game/RSM/<RallyId>/<StageId>/UI/...` inside the stage's own `.ucas`/`.utoc` — never inside `zz_rsm_registry_P`.
- **Plain display texts** use `HistoryType: "Base"` (no string table required).

### Surface and weather of a variant (Stage Manager v0.1.2+)
- `DT_TracksVariants.SurfaceTypes`, `CarSetupDefaultSurfaceType`, `TireCompounds`, the sector `SurfaceType` and **`WeatherConfig`** are copied from the `surface_template_row`. Before v0.1.2 `WeatherConfig` was not copied and stayed the base `template_row`'s value (a tarmac stage built on the Welsh gravel host got the Welsh weather).
- Optional `variants[].weather_config_row` overrides `WeatherConfig` (a `WeatherTrackConfigs` row: `Alsace`, `Greece`, `Livigno`, `MonteCarlo`, `Sweden`, `Wales`). The name must be one a stock variant uses; an unknown name stops the install with an error naming it.
- Optional `variants[].surface_shares` (`{"Tarmac": 0.8, "Gravel": 0.2}`, fractions summing to 1) writes `SurfaceTypes` for mixed stages, main surface first, scaled to the template's total (100). The surface of the `surface_template_row` (car setup, tyres) must not have a smaller share than another surface.
- Optional `variants[].sector_surfaces` gives one `SurfaceTypes` row per `sectors_km` entry. Every name must have a share in `surface_shares` (or be the template's surface when `surface_shares` is absent).
- Older Stage Managers ignore these three fields (§7) and install the pack as before.
- Weather the registry does NOT control: the sky, sun position, date / latitude lighting and weather actors of the host level (`level.template_row`'s world). The weather mix (`WeatherTypesDistribution`) and `OptimalAirTemperature` come from `track.template_row` (`DT_Tracks`); the weekend start time and weather options come from the stock `<Surface>Weekend*` calendar presets.

### 5.1 JSON Schema (Draft 2020-12)

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://rallystudiomaker.com/schemas/rsmstage-menu-card-v1.json",
  "title": "RSM Stage Pack Menu Card v1",
  "type": "object",
  "required": ["format_version", "level", "location", "track", "variants"],
  "properties": {
    "format_version": { "type": "integer", "const": 1 },
    "level": {
      "type": "object",
      "required": ["row_name", "template_row", "package_path", "asset_name"],
      "properties": {
        "row_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,64}$" },
        "template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
        "package_path": { "type": "string", "pattern": "^/Game/RSM/[A-Za-z0-9_]+/[A-Za-z0-9_]+/.+$" },
        "asset_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,64}$" }
      }
    },
    "location": {
      "type": "object",
      "required": ["row_name", "template_row", "name", "history_and_trivia"],
      "properties": {
        "row_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,64}$" },
        "template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
        "name": { "type": "string", "minLength": 1, "maxLength": 120 },
        "history_and_trivia": { "type": "string", "maxLength": 1000 },
        "logo": { "$ref": "#/$defs/texture_entry" },
        "background": { "$ref": "#/$defs/texture_entry" }
      }
    },
    "track": {
      "type": "object",
      "required": ["row_name", "template_row", "name"],
      "properties": {
        "row_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,64}$" },
        "template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
        "name": { "type": "string", "minLength": 1, "maxLength": 120 },
        "map_texture_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
        "track_image_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
        "lobby_track_image_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" }
      }
    },
    "variants": {
      "type": "array",
      "minItems": 1,
      "maxItems": 8,
      "items": {
        "type": "object",
        "required": [
          "row_name",
          "template_row",
          "surface_template_row",
          "name",
          "stage_name",
          "length_km",
          "average_road_width_m",
          "elevation_min_m",
          "elevation_max_m",
          "elevation_start_m",
          "start_lat",
          "start_lon",
          "sectors_km"
        ],
        "properties": {
          "row_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
          "template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
          "surface_template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
          "name": { "type": "string", "minLength": 1, "maxLength": 80 },
          "stage_name": { "type": "string", "minLength": 1, "maxLength": 120 },
          "length_km": { "type": "number", "exclusiveMinimum": 0, "maximum": 200 },
          "average_road_width_m": { "type": "number", "exclusiveMinimum": 1, "maximum": 30 },
          "elevation_min_m": { "type": "number", "minimum": -500, "maximum": 6000 },
          "elevation_max_m": { "type": "number", "minimum": -500, "maximum": 6000 },
          "elevation_start_m": { "type": "number", "minimum": -500, "maximum": 6000 },
          "start_lat": { "type": "number", "minimum": -90, "maximum": 90 },
          "start_lon": { "type": "number", "minimum": -180, "maximum": 180 },
          "sectors_km": {
            "type": "array",
            "minItems": 1,
            "maxItems": 16,
            "items": { "type": "number", "exclusiveMinimum": 0 }
          },
          "variant_image_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
          "lobby_variant_image_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
          "map_small_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
          "elevation_map_row": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
          "weather_config_row": { "type": "string", "minLength": 1, "maxLength": 64 },
          "surface_shares": {
            "type": "object",
            "minProperties": 1,
            "additionalProperties": { "type": "number", "exclusiveMinimum": 0, "maximum": 1 }
          },
          "sector_surfaces": {
            "type": "array",
            "minItems": 1,
            "maxItems": 16,
            "items": { "type": "string", "minLength": 1, "maxLength": 32 }
          }
        }
      }
    },
    "tracks_textures": {
      "type": "array",
      "maxItems": 32,
      "items": { "$ref": "#/$defs/texture_entry" }
    }
  },
  "$defs": {
    "texture_entry": {
      "type": "object",
      "required": ["row_name", "template_row", "package_path", "asset_name"],
      "properties": {
        "row_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,80}$" },
        "template_row": { "type": "string", "minLength": 1, "maxLength": 64 },
        "package_path": { "type": "string", "pattern": "^/Game/RSM/[A-Za-z0-9_]+/[A-Za-z0-9_]+/UI/[A-Za-z0-9_]+$" },
        "asset_name": { "type": "string", "pattern": "^[A-Za-z0-9_]{3,64}$" }
      }
    }
  }
}
```

### 5.2 Example `menu_card.json`

```json
{
  "format_version": 1,
  "level": {
    "row_name": "RdoEs5Bozouls",
    "template_row": "WelesS4HafrenSouth",
    "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/RdoEs5Bozouls",
    "asset_name": "RdoEs5Bozouls"
  },
  "location": {
    "row_name": "RivesDOlt",
    "template_row": "Alsace",
    "name": "Rives d’Olt",
    "history_and_trivia": "The Rallye des Rives d’Olt features narrow tarmac roads through the limestone plateaus, villages and canyons of the northern Aveyron, in Occitanie, France.",
    "logo": {
      "row_name": "RivesDOlt",
      "template_row": "Alsace",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RallyRivesDOltLogo",
      "asset_name": "T_RallyRivesDOltLogo"
    },
    "background": {
      "row_name": "RivesDOlt",
      "template_row": "Alsace",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RallyRivesDOltBg",
      "asset_name": "T_RallyRivesDOltBg"
    }
  },
  "track": {
    "row_name": "RdoEs5Bozouls",
    "template_row": "WalesS4HafrenSouth",
    "name": "ES5 Bozouls - Bessuejouls",
    "map_texture_row": "RdoEs5BozoulsTrack",
    "track_image_row": "RdoEs5BozoulsBackground",
    "lobby_track_image_row": "RdoEs5BozoulsBackground"
  },
  "variants": [
    {
      "row_name": "RdoEs5BozoulsFullForward",
      "template_row": "WelesS4HafrenSouthFullForward",
      "surface_template_row": "AlsaceS2MunsterFullForward",
      "name": "ES5",
      "stage_name": "ES5 Bozouls - Bessuejouls",
      "length_km": 10.3,
      "average_road_width_m": 4.3,
      "elevation_min_m": 355.2,
      "elevation_max_m": 594.9,
      "elevation_start_m": 576.8,
      "start_lat": 44.4898,
      "start_lon": 2.7112,
      "sectors_km": [3.465, 3.5, 3.318],
      "variant_image_row": "RdoEs5BozoulsFullForward_VariantImage",
      "lobby_variant_image_row": "RdoEs5BozoulsFullForward_Lobby",
      "map_small_row": "RdoEs5BozoulsFullForward_VariantMap",
      "elevation_map_row": "RdoEs5BozoulsFullForward_Elevation"
    }
  ],
  "tracks_textures": [
    {
      "row_name": "RdoEs5BozoulsTrack",
      "template_row": "HafrenSouthTrack",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5Map",
      "asset_name": "T_RdoEs5Map"
    },
    {
      "row_name": "RdoEs5BozoulsBackground",
      "template_row": "HafrenSouthBackground",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5Backdrop",
      "asset_name": "T_RdoEs5Backdrop"
    },
    {
      "row_name": "RdoEs5BozoulsFullForward_VariantImage",
      "template_row": "Wales_Severn",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5Banner",
      "asset_name": "T_RdoEs5Banner"
    },
    {
      "row_name": "RdoEs5BozoulsFullForward_Lobby",
      "template_row": "Afon_Lobby",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5Lobby",
      "asset_name": "T_RdoEs5Lobby"
    },
    {
      "row_name": "RdoEs5BozoulsFullForward_VariantMap",
      "template_row": "HafrenSouthFullForward_VariantMap",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5MapSmall",
      "asset_name": "T_RdoEs5MapSmall"
    },
    {
      "row_name": "RdoEs5BozoulsFullForward_Elevation",
      "template_row": "HafrenSouthFullForward_Elevation",
      "package_path": "/Game/RSM/RivesDOlt/Es5Bozouls/UI/T_RdoEs5Elevation",
      "asset_name": "T_RdoEs5Elevation"
    }
  ]
}
```

---

## 6. Untrusted-Data Validation Rules

Every `.rsmstage` file is treated as **untrusted input** from the internet. All checks below MUST pass **before a single byte is written to `<game>\acr\Content\Paks\~mods`**:

1. **ZIP64 integrity & STORE-only:**
   - Reject invalid ZIP64 headers, encrypted entries, symlinks/special Unix file modes, duplicate entry names, or any entry with `compression_method != 0` (STORE).
   - Entry set MUST match `{ "manifest.json" } ∪ { f.path for f in manifest.files }` with zero extra or missing files.
2. **Path safety:**
   - Reject any path containing `..`, leading `/` or `\`, backslashes `\`, drive letters (`C:`), NUL/control characters (`0x00–0x1F`), trailing dots/spaces, or Windows reserved names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9`).
3. **Strict file allowlist & size limits:**
   - `manifest.json`: UTF-8 JSON, max **64 KiB**.
   - `menu_card.json`: UTF-8 JSON, max **128 KiB**.
   - `stage/zz_rsm_<rally_id>_<stage_id>_P.pak`: exact match to `manifest.rally_id` & `manifest.stage_id`, max **16 MiB** (typically 347 bytes).
   - `stage/zz_rsm_<rally_id>_<stage_id>_P.utoc`: exact match, max **256 MiB**.
   - `stage/zz_rsm_<rally_id>_<stage_id>_P.ucas`: exact match, max **64 GiB**.
   - `media/<name>.(png|jpg|jpeg)`: **1 to 3 files**, filename `^[a-z0-9_-]{1,48}\.(png|jpg|jpeg)$`, max **8 MiB** each, max **4096 × 4096** decoded dimensions, verified by magic bytes and safe decoder.
   - **Forbidden:** Any `.exe`, `.dll`, `.bat`, `.ps1`, `.ini`, loose `.uasset`, or any registry pack (`zz_rsm_registry_P`, `zz_acrxs_*`, etc.).
4. **URL & metadata safety:**
   - `maker_url`, if present, MUST parse as `https://` with a non-empty public hostname, no userinfo (`user:pass@`), and no `http://`, `file://`, `javascript:`, or local loopback/private IP.
5. **UE package path confinement:**
   - Every `package_path` in `menu_card.json` MUST begin with `/Game/RSM/<RallyId>/<StageId>/` (case-insensitive match on `<RallyId>` and `<StageId>`).
   - `level.row_name` MUST equal `track.row_name` and `level.asset_name`.
6. **Full SHA-256 verification before write:**
   - Stream-read every entry listed in `manifest.files[]`, verify exact byte size and SHA-256 hash against `manifest.files[]`, and verify the canonical `build_id` (§4.1) matches `manifest.build_id`.
   - Write stage files to a staging temp file on the target drive and atomically rename into `~mods` only after hash verification succeeds; on any mismatch or error, delete staging files and leave `~mods` untouched.

---

## 7. Forward & Backward Compatibility

- **Backward compatibility (forever):** Every future version of RSM Stage Manager MUST continue to read and install `format_version: 1` packs permanently.
- **Newer major formats:** If a pack declares `format_version > max_supported`, the Stage Manager MUST reject it cleanly and tell the user to update RSM Stage Manager.
- **Forward compatibility (within v1):** Parsers MUST ignore unknown optional fields in `manifest.json` and `menu_card.json` (do NOT set `additionalProperties: false` in runtime validators for minor additions). Unknown **files** in the ZIP archive remain strictly rejected by §6.3.

---

## 8. Legacy `zz_aveyron_*` Detection & Migration Rule

Early single-stage ES5 installs placed `zz_aveyron_s_es5bozouls_P.{pak,utoc,ucas}` and `zz_aveyron_registry_P.{pak,utoc,ucas}` directly in `<game>\acr\Content\Paks\~mods`.

1. **Detection:** On startup and before any install, the Stage Manager scans `~mods` for `zz_aveyron_registry_P.*` and `zz_aveyron_s_es5bozouls_P.*`. These are recognized as **legacy RSM single-stage files**, distinct from third-party foreign registries (`zz_acrxs_registry_P`, `pakchunk99-WrcgTables_P`).
2. **Automatic migration when new-scheme ES5 arrives:**
   - When the user drops a `.rsmstage` pack whose `manifest.legacy_replaces` lists `zz_aveyron_s_es5bozouls_P` and `zz_aveyron_registry_P`, the Action Preview enters **Migrate & Install** mode.
   - The preview explicitly lists the legacy `zz_aveyron_*` files to remove, the new `zz_rsm_rivesdolt_es5bozouls_P.*` files to install, and the merged `zz_rsm_registry_P.*` to build.
   - Only **after** the incoming `.rsmstage` passes full SHA-256 verification (§6.6) does the manager record the migration in the crash journal, remove the legacy `zz_aveyron_*` triplets, move the verified `zz_rsm_*` triplet into `~mods`, and build `zz_rsm_registry_P`.
3. **Installing a different RSM stage while legacy Aveyron is present:**
   - Because `zz_aveyron_registry_P` overrides the 7 stock menu tables as a whole, the Stage Manager MUST NOT silently coexist with it. It warns the user that the legacy single-stage ES5 registry is installed and instructs them to either install the updated `.rsmstage` ES5 pack (to migrate automatically) or remove the legacy `zz_aveyron_registry_P.*` files first.

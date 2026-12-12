# design-brief.md — RSM Stage Manager

Last Updated: 2026-12-01

## References studied
- In-domain: **Prism Launcher** (prismlauncher.org) — Clean, zero-fluff desktop utility for managing large game packs; makes instance/pack status, disk footprint, and safe atomic updates legible in a single flat window without launcher bloat.
- In-domain: **Content Manager for Assetto Corsa** (assettocorsa.club/content-manager) — Proves that sim-racing players want direct drag-and-drop installation, immediate visibility of installed tracks grouped cleanly, and clear conflict/integrity diagnostics rather than hidden wizards.
- In-domain: **Steam Storage Manager** (store.steampowered.com) — Exemplifies honest disk-space accounting before multi-gigabyte operations: exact pack size, target drive free space, and deterministic progress readouts in tabular numerals.
- Out-of-domain: **Rally Studio Maker Web Design System (`DESIGN.md`) & Start-Line Ko-fi Sign (`SIGN_DESIGN.md`)** — Establishes the exact RSM brand family ("The Road Book of a Tool"): Start-Board Ink (`#0c0d10`), Graphite (`#16181d`), Road-Book Cream (`#efebe2`), Tape Yellow (`#f4be1e`), the 4–6px French tricolour bar, Archivo + Azeret Mono tabular figures, flat 0-shadow geometry, and the Start-Line Ko-fi QR board.
- Out-of-domain: **FIA Rally Road Books & Otl Aicher's Munich 1972 / SBB Signage** — One grotesque family, flat print surfaces separated by crisp 1px/3px rules rather than drop shadows, one signal colour, and tabular instrument numerals where every row owns exactly one fact.
- Out-of-domain: **Linear Desktop** (linear.app) — Fast keyboard-first navigation, crisp focus rings, inline contextual previews instead of stacked modal dialogs, and zero wasted chrome.

## Direction
**RSM Stage Manager** is a compact, English-only Windows desktop utility styled as **"The Road Book of a Tool"**. It shares the exact flat-print visual language of Rally Studio Maker: a Start-Board Ink (`#0c0d10`) frame and persistent right rail paired with a Road-Book Cream (`#efebe2`) working sheet ruled into crisp rows. Tape Yellow (`#f4be1e`) is the single action signal, Azeret Mono carries all tabular technical figures (`build_number`, short `build_id`, GB sizes, drive free space), and the Fixed RSM Start-Line Ko-fi Block stays pinned and scannable at all times.

It deliberately refuses to be a "gaming launcher": no dark neon gradients, no frosted glass, no drop shadows, no rounded cards, no green or red status traffic lights, no emoji, no marketing copy, and no stacked "Are you sure?" popups. Every mutating action shows an honest inline Action Preview of exact files, byte sizes, and drive space before touching the game folder.

## Users & core action
- **Who the user is:**
  1. **Assetto Corsa Rally (ACR) players on Windows** who downloaded a `.rsmstage` pack (often 7+ GB) and want it installed cleanly alongside other custom rallies without breaking stock menus or guessing `~mods` load order.
  2. **Stage makers** testing new `.rsmstage` builds iteratively and verifying exact `build_number` / `build_id` hashes.
- **The ONE core action:** **Install (or update) a `.rsmstage` pack into ACR and rebuild the merged stage registry (`zz_rsm_registry_P`)** — reachable in **2 steps** (1. drag-and-drop a `.rsmstage` file or click `ADD STAGE`; 2. review the inline Action Preview and click `INSTALL` / `UPDATE`).

## Key flows

### Flow 1 — First-time launch & ACR detection (0–2 steps)
1. App launches, runs startup self-check (including embedded `kofi_qr.png` MD5 check and bundled `acrtool`/`retoc`/`usmap` check), and auto-detects ACR via Steam (`appmanifest_3917090.acf` for AppID `3917090`).
2. If found: opens directly to the Empty or Installed Stages view (**0 steps**).
3. If not found: enters State 2 (`Game not found`) -> user clicks `LOCATE ACR FOLDER` and picks the game root (**2 steps**).

### Flow 2 — Install a new `.rsmstage` pack (2 steps)
1. User drags a `.rsmstage` file onto the window (or clicks `ADD STAGE` / presses `Ctrl+O`).
2. Manager inspects the ZIP64 header, validates `manifest.json`, `menu_card.json`, file allowlist, free disk space, and conflicts, then opens the inline **Action Preview** (State 7).
3. User clicks `INSTALL` -> Manager streams single-pass SHA-256 verification, writes the crash journal, copies the verified `zz_rsm_<rally>_<stage>_P.{pak,utoc,ucas}` triplet into `~mods`, rebuilds the single merged `zz_rsm_registry_P`, clears the journal, and returns to the Installed Stages list.

### Flow 3 — Update an installed stage (2 steps)
1. User drops a newer `.rsmstage` pack (higher `build_number`) for an already-installed `rally_id`/`stage_id` (or clicks `UPDATE` in Phase 2 when an update is available).
2. Inline **Action Preview** compares installed vs incoming `display_label`, `build_number`, short `build_id`, and net disk delta -> user clicks `UPDATE`.

### Flow 4 — Remove an installed stage (2 steps)
1. User selects a stage row and clicks `REMOVE` (or presses `Delete`).
2. Inline **Action Preview** lists the exact triplet files to delete and GB freed -> user clicks `REMOVE` -> Manager removes the triplet, rebuilds `zz_rsm_registry_P` from remaining installed stages (or removes `zz_rsm_registry_P` if 0 stages remain).

### Flow 5 — Migrate legacy `zz_aveyron_*` install (1–2 steps)
1. Manager detects legacy `zz_aveyron_s_es5bozouls_P.*` / `zz_aveyron_registry_P.*` in `~mods` when a new-scheme ES5 `.rsmstage` pack is dropped.
2. Action Preview clearly lists the legacy files to remove and the new `zz_rsm_*` + merged `zz_rsm_registry_P` files to write -> user clicks `MIGRATE & INSTALL`.

### Flow 6 — Crash journal recovery (1 step)
1. On startup, if an unfinished operation journal exists from a crash or power cut, Manager opens the Recovery sheet explaining what was interrupted.
2. User clicks `ROLL BACK TO CLEAN STATE` (or `RETRY` if source pack is still present).

## States

All 16 window states are designed explicitly. In States 1–14 and 16, the **Fixed RSM Start-Line Ko-fi Block** remains pinned in the right Start-Board Ink rail. Every state uses English-only copy, zero emoji, zero green, and zero red for status.

| # | State | Trigger | Layout & Visual Behavior | Primary / Secondary Actions |
|---|---|---|---|---|
| 1 | **First start** | Initial launch before config is saved | Cream sheet shows minimal start-board progress line: `"Looking for Assetto Corsa Rally..."` with Azeret Mono path probe status. Auto-advances within <1 s on detection. | `LOCATE MANUALLY` (ghost/ink button if scan takes >1.5 s) |
| 2 | **Game not found** | ACR not found in Steam libraries or saved path missing | Cream sheet with 3px Paper Ink top rule, headline `"ASSETTO CORSA RALLY NOT FOUND"`, plain one-line explanation (`"Select your Assetto Corsa Rally folder (the one containing acr\Content\Paks)."`), and last checked path in Azeret Mono. | Primary (Yellow): `LOCATE ACR FOLDER` / Secondary (Ink): `RECHECK` |
| 3 | **Game running** | ACR executable process is active | Top of Cream sheet displays a full-width Start-Board Ink banner with a 4px Tape Yellow left bar: `"ASSETTO CORSA RALLY IS RUNNING — Close the game before installing, updating, or removing stages."` Installed stages remain readable; all mutating buttons are disabled. Auto-unlocks when ACR exits. | `RECHECK NOW` (auto-polls every 2 s) |
| 4 | **Empty** | ACR found, 0 RSM stages installed | Cream sheet presents a large ruled drop zone (2px dashed Paper Ink border, drawn tulip/road-arrow SVG) with headline `"NO STAGES INSTALLED"` and body `"Drop a .rsmstage file anywhere in this window, or choose one from your computer."` | Primary (Yellow): `ADD .RSMSTAGE FILE` |
| 5 | **1 stage installed** | Exactly 1 RSM stage installed | Cream sheet shows 1 Rally Group Header (3px Paper Ink rule, uppercase rally name, `1 STAGE • 7.4 GB` in Azeret Mono) and 1 expanded stage row: thumbnail (`media/01_*` in 1.5px Paper Ink frame), stage name (Archivo 800), maker name + `https://` link if set, `display_label` (if set), `build_number` (`b18-20261201-2015`), short `build_id` (`a3f9c012`), size on disk (`7.43 GB`). Bottom drop hint: `"Drop another .rsmstage file to add or update."` | Row actions: `REMOVE` (Ink outline); Top bar: `ADD STAGE` (Yellow) |
| 6 | **Many stages grouped by rally** | 2+ stages across 1+ rallies | Cream sheet scrolls vertically while top bar and right Ko-fi rail stay fixed. Stages are grouped under 3px-ruled uppercase Rally Headers (e.g. `RIVES D'OLT`, `TEST RALLY`) with per-rally count and GB total in Azeret Mono. Each stage is a compact 1px-ruled row showing thumbnail, stage name, `display_label` (if any), `build_number`, short `build_id`, size, and `REMOVE`. Selecting a row expands/shows media preview and full details without opening a modal. Quick text filter appears when >= 6 stages are installed. | Top bar: `ADD STAGE` (Yellow); Row: `DETAILS`, `REMOVE` |
| 7 | **Action preview** | User drops/picks a valid `.rsmstage`, or clicks `REMOVE` / `MIGRATE` | Replaces the list inline on the Cream sheet (no stacked popup). Header: `"INSTALL STAGE"` / `"UPDATE STAGE"` / `"REMOVE STAGE"`. Shows: stage & rally name, maker name + `https://` URL, version plate (`display_label`, `build_number`, short `build_id`; for updates shows `Current -> New`), ruled **Files** table (exact paths in `~mods` + sizes in Azeret Mono), **Disk Space** bar & figures (`Pack: 7.43 GB • Free on E:\: 84.20 GB • After: 76.77 GB`), and note `"Rebuilds zz_rsm_registry_P for all installed RSM stages."` | Primary (Yellow): `INSTALL` (or `UPDATE` / `REMOVE` / `MIGRATE & INSTALL`) / Secondary (Ink): `CANCEL` |
| 8 | **Progress + crash journal recovery** | Active install/update/remove, OR incomplete journal found at startup | **Progress:** Inline Cream sheet with 3-step ruled checklist (`1. Verify SHA-256`, `2. Write stage pack`, `3. Rebuild stage registry`), determinate flat Tape Yellow bar inside a 1.5px Paper Ink track, live Azeret Mono readout (`3.21 / 7.43 GB • 410 MB/s • 43%`). `CANCEL` allowed during verification/staging. **Crash recovery (on startup):** Ink-header notice `"PREVIOUS OPERATION INTERRUPTED"`, names the stage and step from the journal, explains that `~mods` may be incomplete. | Progress: `CANCEL` (when safe) / Recovery: Primary (Yellow) `ROLL BACK TO CLEAN STATE`, Secondary (Ink) `RETRY` |
| 9 | **Update available** | Dropped pack has higher `build_number` than installed stage (or Phase 2 update notice) | On stage row (Phase 2): square Tape Yellow mono chip `UPDATE AVAILABLE` next to `build_number`. On drop: opens Action Preview (State 7) in Update mode comparing installed `build_number` / `display_label` / short `build_id` against incoming values. If dropped pack has identical `build_id`: shows `"ALREADY INSTALLED (SAME BUILD)"` with `build_id` and disables redundant install (offers `REINSTALL` only if files on disk fail check). | Primary (Yellow): `UPDATE` / Secondary (Ink): `CANCEL` |
| 10 | **No disk space** | Required space (pack size + 512 MB safety margin) exceeds target drive free space | Shown inside Action Preview (State 7). Disk Space row highlights in Start-Board Ink fill with Tape Yellow bold text: `"NOT ENOUGH SPACE ON DRIVE E:\ — Need 7.93 GB, only 4.12 GB free. Free at least 3.81 GB to continue."` Primary `INSTALL` button is disabled. | Secondary (Ink): `RECHECK SPACE`, `CANCEL` |
| 11 | **Broken / tampered / unsafe pack** | Invalid ZIP64, non-STORE entry, SHA-256 mismatch, missing/invalid `manifest.json` or `menu_card.json`, path traversal, disallowed file, non-`https://` URL, oversized media | Inline Cream sheet with heavy 6px Start-Board Ink top edge and Tape Yellow `PACK REJECTED` tag. Plain-English headline (`"THIS FILE CANNOT BE INSTALLED"`), specific technical reason in Azeret Mono (e.g. `SHA-256 mismatch on stage/zz_rsm_..._P.ucas` or `Unsafe path rejected`), explicit reassurance `"No files were written to your game folder."`, and fix guidance (`"Re-download the .rsmstage file from the maker."`). | Primary (Ink): `BACK TO STAGES` / Secondary: `COPY DETAILS` |
| 12 | **Foreign mod conflict** | Another mod in `~mods` overrides `/Data/Database/Main/` menu tables (e.g. `zz_acrxs_registry_P`, `pakchunk99-WrcgTables_P`) | Persistent Ink-and-Yellow warning band above the stage list (and blocking notice in Action Preview). Lists exact conflicting filename(s) in Azeret Mono, explains that ACR loads only one menu registry at a time so stages from one side would disappear, and refuses silent overwrite. | Primary (Yellow): `OPEN ~MODS FOLDER` / Secondary (Ink): `RECHECK` |
| 13 | **Newer unsupported game version** | Steam `appmanifest_3917090.acf` `buildid` is newer than supported or stock table extraction fails schema check | Ink-and-Yellow banner at top of Cream sheet: `"GAME UPDATED — MANAGER UPDATE NEEDED"`. Displays detected `buildid` vs last verified `buildid` in Azeret Mono. Explains that registry rebuild is paused so stock ACR menus are not broken. Installed stages remain viewable. | `RECHECK`, `OPEN ABOUT` (to check version) |
| 14 | **Offline** | No network access (normal in Phase 1; relevant for Phase 2 catalog/update checks) | Local `.rsmstage` install/update/remove works 100% offline with zero nag banners. When an explicit online check fails, a quiet Steel Grey mono readout appears in the top bar (`OFFLINE`) with a non-blocking retry link. | `RETRY` (only on explicit online action) |
| 15 | **Self-check failed** | Startup check fails: embedded `kofi_qr.png` MD5 != `e0a0e0852c60231599c70c2b8ab310f6`, missing/corrupt bundled `acrtool`/`retoc`/`usmap`, or tampered app resources | Full-window Start-Board Ink lock screen with Tape Yellow `INTEGRITY CHECK FAILED` plate. Lists exact failed component/hash in Azeret Mono. All stage operations are disabled. Instructs user to re-download the official RSM Stage Manager package. | Primary (Yellow): `COPY DIAGNOSTICS` / Secondary (Ghost): `EXIT` |
| 16 | **About box** | User clicks `ABOUT` in top bar | Single clean Cream sheet overlay (0 shadow, 2px Paper Ink border, `Escape` to close). Shows: `RSM STAGE MANAGER`, app version, supported `format_version`, bundled tool versions (`acrtool`, `retoc`, `usmap`), maker `El Corto Maltese`, link `https://ko-fi.com/cortomaltess`, open-source licenses, and logs folder link. Never displays personal email or surname. | `COPY DIAGNOSTICS`, `OPEN LOGS FOLDER`, `CLOSE` |

## Typography
Two self-hosted/bundled fonts from the RSM design system (`DESIGN.md`), with zero third-party web font fetches at runtime:

- **Primary Sans (`Archivo`)** — bundled TTF/OTF (fallback: `Segoe UI, system-ui, sans-serif`):
  - **Window / Section Headline:** `Archivo 900`, `22px–26px`, line-height `1.05`, uppercase, tracking `-0.01em`.
  - **Rally Group Header:** `Archivo 900`, `16px`, line-height `1.1`, uppercase, tracking `+0.03em`, over a 3px Paper Ink rule.
  - **Stage Title / Case Heading:** `Archivo 800`, `15px–16px`, line-height `1.2`, sentence case.
  - **Body Copy:** `Archivo 400`, `14px`, line-height `1.5`, sentence case (max measure `56ch`).
  - **Buttons & Chrome Labels:** `Archivo 800`, `13px–14px`, line-height `1`, uppercase, tracking `+0.04em`.
- **Instrument Mono (`Azeret Mono`)** — bundled TTF/OTF (fallback: `Cascadia Mono, Consolas, ui-monospace`), **always `font-feature-settings: "tnum"` (tabular figures)**:
  - **Key Figures (GB sizes, free space, progress %):** `Azeret Mono 700`, `15px–20px`, line-height `1.1`.
  - **Metadata Tags (`build_number`, short `build_id`, `game_build_id`, file paths, Ko-fi URL):** `Azeret Mono 500`, `12px–13px`, line-height `1.35`.

**Strict Typography Rules:**
- **Caps-for-Signs Rule:** Uppercase is restricted to window/section headlines, rally group headers, buttons, and status plates. Body copy, stage names, error explanations, and captions stay sentence case.
- **Instrument Rule:** `Azeret Mono` is strictly for numbers, hashes, file paths, and short tags — never for paragraphs or body text.

## Color
Exact tokens from `DESIGN.md`, adapted for a two-ground native desktop window:

| Role | Token | Hex | Allowed Usage |
|---|---|---|---|
| Frame & Right Rail Ground | `ink` (Start-Board Ink) | `#0c0d10` | Top bar, pinned right rail, blocking banners, ink buttons on cream |
| Secondary Dark Surface | `graphite` (Graphite) | `#16181d` | Subtle panels on ink (e.g. game path plate, Ko-fi rail sub-panel) |
| Dark Divider | `rule` (Ink Rule) | `#2a2d34` | 1px dividers and borders on ink/graphite |
| Primary Text on Ink | `text` (Warm White) | `#f2efe8` | Headlines, labels, and body text on ink/graphite |
| Secondary Text on Ink | `text-2` (Steel Grey) | `#a9adb6` | Captions, secondary metadata, offline/pending markers on ink |
| Working Sheet Ground | `cream` (Road-Book Cream) | `#efebe2` | Main working sheet (stage list, empty state, Action Preview, Progress, About) |
| Light Divider | `cream-rule` (Cream Rule) | `#d6d0c2` | 1px horizontal rules between stage rows and file preview rows |
| Primary Text on Cream | `paper-ink` (Paper Ink) | `#14161a` | Headlines, 3px section rules, 1.5px thumbnail frames, QR board border, focus rings on cream |
| Body Text on Cream | `paper-body` (Paper Body) | `#2a2c31` | Running body copy and descriptions on cream |
| Secondary Text on Cream | `paper-2` (Paper Grey) | `#4a4d55` | Captions, secondary labels, timestamps on cream |
| Primary Accent | `yellow` (Tape Yellow) | `#f4be1e` | Primary CTA fill, Ko-fi QR board ground, progress bar fill, drawn completion ticks, update tag, focus ring on ink |
| Primary Accent Hover | `yellow-deep` (Deep Tape Yellow) | `#e0aa0a` | Hover state of yellow buttons, link underlines on cream |
| French Tricolour Bar | `fr-blue` / `fr-white` / `fr-red` | `#2a56b0` / `#f5f5f0` / `#d7263d` | **ONLY** drawn together in that order as three equal hard bands (4px–6px) on the top bar brand accent and inside the Ko-fi block |

**Color Logic & Prohibitions:**
- **One Signal Rule:** Tape Yellow (`#f4be1e`) is the ONLY accent colour. Never set body text in yellow on cream.
- **No Green:** Green is completely banned, including for "installed" or "success" states. Completed steps use a drawn Tape Yellow tick on Ink or Paper Ink tick on Cream.
- **No Red for Status:** Red (`#d7263d`) exists ONLY as the third band of the French tricolour bar. Errors, conflicts, and blocks use high-contrast Start-Board Ink (`#0c0d10`) + Tape Yellow (`#f4be1e`) plates and crisp bold typography — never red badges or red text.

## Layout & spacing
- **Window geometry:** Default `1040 × 680 px`, minimum `840 × 580 px`, resizable, Windows DPI-aware (`100%`–`200%`).
- **Base spacing unit:** `4px` grid (`8px` tight, `16px` standard, `24px` section padding, `32px` major breaks).
- **Persistent shell:**
  - **Top Bar (`56px` tall, Start-Board Ink `#0c0d10`):** 4px French tricolour bar along the top edge (`fr-blue`, `fr-white`, `fr-red`); left: RSM Studio mark (26px) + `RSM STAGE MANAGER` (`MANAGER` in Tape Yellow); center-right: compact ACR path/build plate in Azeret Mono; right: `ADD STAGE` (small Yellow button, `38px` tall) and `ABOUT` (Ghost button).
  - **Main Split:**
    - **Left Working Sheet (`1fr`, Road-Book Cream `#efebe2`, `24px` padding):** Independent vertical scroll for stage lists; hosts States 1–14 inline.
    - **Right Fixed Rail (`296px` fixed width, Start-Board Ink `#0c0d10`, separated by a `3px` Paper Ink / Ink Rule vertical seam):** Top area shows compact storage summary (installed stages count, total RSM GB, drive free space in Azeret Mono); bottom area pins the **Fixed RSM Start-Line Ko-fi Block** so it never scrolls out of sight.
- **Geometry & Depth:**
  - Flat print: **0 drop shadows**, **0 blur**.
  - Corners: `0px` on sheets, stage rows, thumbnails, progress tracks, tags, and the Ko-fi board; `3px` max on buttons, inputs, and focus rings (`2px`–`3px`).
  - Separation via `1px` rules (`rule` / `cream-rule`), `3px` section rules, and ink-vs-cream ground changes.

## Motion
- **Allowed motion (functional only):**
  - Button hover: background shifts to `yellow-deep` (or 8% Warm White on Ghost) in `120ms ease-out`.
  - Progress bar fill: smooth width update (`100ms linear`) tied to real verified byte counts.
  - Inline sheet swap (List <-> Action Preview): instant or `100ms` opacity fade.
- **Never animates:**
  - The Fixed RSM Start-Line Ko-fi Block and its QR code.
  - The French tricolour bar.
  - Idle/ambient pulses, bounces, or spinners on static screens.
- **Reduced motion:** Respects Windows `SPI_GETCLIENTAREAANIMATION` / `prefers-reduced-motion: reduce` — all transitions drop to `0ms` immediately.

## Signature elements

### 1. Fixed RSM Start-Line Ko-fi Block (always visible)
Pinned at the bottom of the right Start-Board Ink rail in every operational state (States 1–14):
- **Frame:** Square (`0px` radius) Tape Yellow (`#f4be1e`) board with a `2px` Paper Ink (`#14161a`) border and `12px` internal padding.
- **Top header:** `"CREATED WITH RALLY STUDIO MAKER"` (`Archivo 800`, `11px`, uppercase, `+0.05em`, Paper Ink) above a `4px` French tricolour bar (`fr-blue` / `fr-white` / `fr-red`).
- **QR Panel:** Pure white (`#ffffff`) square quiet zone (minimum 4 QR modules margin on all sides) holding the **unmodified `kofi_qr.png`** (`264 × 264 px`).
  - **Scaling rule:** Rendered strictly with **integer nearest-neighbour scaling** (pixel-exact, `image-rendering: pixelated` / `NearestNeighbor`). Because `kofi_qr.png` is `264 × 264` (33 modules × 8 px/module), render at `1×` (`264 × 264` logical px, or `198 × 198` = 6 px/module integer-exact if rail width requires; recommended rail width `312px` or `296px` with `198px` / `264px` exact integer multiple — **never fractional bilinear/bicubic resampling**).
- **Support line:** `"Buy me a coffee • Help me make more stages"` (`Archivo 800`, `11px–12px`, uppercase, Paper Ink).
- **URL line:** Clickable/copyable plain text `https://ko-fi.com/cortomaltess` (`Azeret Mono 700`, `12px`, Paper Ink with `2px` Paper Ink underline on hover).
- **No Ko-fi logo** anywhere in or around the block.
- **Embedded QR asset (open-source note):** `kofi_qr.png` is embedded into the compiled executable binary. The earlier startup hash hard-lock was removed in the MIT open-source release so contributors and forks can freely modify assets and build from source.

### 2. Ruled Road-Book Stage List & Inline Action Preview
- Rally groups open with a `3px` Paper Ink rule and uppercase Archivo 900 title; stages sit on `1px` Cream Rule rows with `Azeret Mono` tabular figures for `build_number`, short `build_id` (first 8–10 hex chars), and GB size.
- `display_label` (when provided by the maker, e.g. `1.0`) is shown as a clean human label next to the stage name, while `build_number` (`b18-20261201-2015`) is clearly shown as the authoritative build order and short `build_id` (`a3f9c012`) as the exact file fingerprint.
- Every install, update, migration, or removal opens the inline Action Preview sheet with exact file paths, disk delta, and drive free space before writing a single byte.

### 3. Drawn Studio-Grammar Vector Icons
- All icons (checkmarks, tulips, drop-zone road arrow, warning stop mark, folder icon) are crisp inline SVGs using the Studio mark stroke grammar (start dot, round-capped stroke, filled arrowhead, 2-border drawn ticks). No emoji and no generic icon packs.

## Banned in this project
In addition to the default slop list in `design-guidelines.md`, the following are strictly banned in RSM Stage Manager:
- **Green** anywhere in the UI (not for brand, not for "installed", not for success).
- **Red** for errors, warnings, conflicts, or status badges (red appears ONLY inside the 4–6px French tricolour bar).
- **Ko-fi logo**, **Steam logo**, **Assetto Corsa Rally logo**, or any **emoji**.
- **Drop shadows**, **glassmorphism / backdrop blur**, and **blended gradients**.
- **Rounded cards** (corners stop at `0px` on sheets/boards/thumbnails and `3px` max on buttons/inputs).
- **Non-English UI text** (window language is strictly English).
- **Personal email or surname** anywhere in UI, About box, manifests, or logs (maker identity is `El Corto Maltese` / `https://ko-fi.com/cortomaltess`).
- **Fractional or smoothed scaling** of `kofi_qr.png`, or loading `kofi_qr.png` from an external unverified file.
- **Stacked confirmation modals** or vague `"Are you sure?"` dialogs that omit exact filenames and disk sizes.
- **Ordering stages or updates by `display_label`** (ordering uses `build_number` only).

## Accessibility
- **Contrast targets (WCAG AA+):**
  - Minimum `4.5:1` for all body text, labels, and mono tags; minimum `3:1` for large headlines and UI borders.
  - Verified pairs: Paper Ink (`#14161a`) on Road-Book Cream (`#efebe2`) ≈ `15.5:1`; Paper Ink (`#14161a`) on Tape Yellow (`#f4be1e`) ≈ `10.8:1`; Warm White (`#f2efe8`) on Start-Board Ink (`#0c0d10`) ≈ `16.8:1`; Steel Grey (`#a9adb6`) on Start-Board Ink (`#0c0d10`) ≈ `8.6:1`.
- **Minimum sizes & DPI:** Body text >= `14px`, mono tags >= `12px`, clickable controls >= `36px` tall (`44px` for primary CTAs). Full support for Windows DPI scaling (`100%`, `125%`, `150%`, `200%`) without text clipping.
- **Keyboard navigation & focus order:**
  - Every control is reachable and operable via keyboard alone.
  - **Focus order (`Tab` / `Shift+Tab`):**
    1. Top bar: `ACR folder / status` -> `ADD STAGE` -> `ABOUT`.
    2. Main working sheet: active alert banner action (if any) -> filter input (if >= 6 stages) -> Rally group headers -> Stage rows (and their `DETAILS` / `REMOVE` buttons) -> Inline Action Preview (`INSTALL`/`UPDATE`/`REMOVE`, `CANCEL`).
    3. Right Fixed Rail: `https://ko-fi.com/cortomaltess` link -> `COPY URL` button.
  - **Keyboard shortcuts:**
    - `Ctrl+O`: Open `.rsmstage` file picker.
    - `Up` / `Down`: Move selection across stage rows.
    - `Enter` / `Space`: Activate focused button or toggle stage details.
    - `Delete`: Open Action Preview to remove the focused stage.
    - `Escape`: Cancel Action Preview or close About box.
    - `F5`: Recheck ACR status, `~mods` conflicts, and disk space.
  - **Focus ring:** `3px` solid Tape Yellow (`#f4be1e`) at `2px` offset on Ink/Graphite surfaces; `3px` solid Paper Ink (`#14161a`) at `2px` offset on Cream or Tape Yellow surfaces. Never removed (`outline: none` is banned).
- **Screen-reader accessible names (Windows UI Automation / ARIA):**
  - Top bar: `navigation "Application actions"`, `button "Add stage pack (.rsmstage)"`, `button "About RSM Stage Manager"`.
  - Main sheet: `main "Stage workspace"`, `region "Installed stages"`.
  - Rally header: `heading level 2 "Rives d'Olt, 1 stage, 7.43 gigabytes"`.
  - Stage row: `listitem "ES5 Bozouls - Bessuejouls, label 1.0, build b18-20261201-2015, ID a3f9c012, 7.43 gigabytes"` with explicit child buttons `button "Remove ES5 Bozouls - Bessuejouls"` and `button "Show details for ES5 Bozouls - Bessuejouls"`.
  - Action Preview: `region "Action preview: Install ES5 Bozouls - Bessuejouls"`, `table "Files to write"`, `button "Install ES5 Bozouls - Bessuejouls"`, `button "Cancel"`.
  - Progress: `progressbar "Installing ES5 Bozouls - Bessuejouls, step 1 of 3, Verifying SHA-256, 43 percent"`.
  - Fixed Ko-fi Block: `complementary "Support El Corto Maltese on Ko-fi"`, `img "QR code for https://ko-fi.com/cortomaltess"`, `link "Open https://ko-fi.com/cortomaltess in browser"`.
  - Live regions: `polite` announcements for verification/copy progress milestones and completed actions; `assertive` announcements for Game Running lock, Pack Rejected, Foreign Mod Conflict, No Disk Space, and Self-check Failed.

# Changelog

All notable changes to **RSM Stage Manager** are documented in this file.

## [0.1.4] - 2026-12-22

### In-App Auto-Updater
- **Non-blocking startup & manual update checks (`updater.rs`):** Checks `https://rallystudiomaker.com/updates/manager-latest.json` (`rsm_manager_update_manifest/1`) asynchronously on launch (silent when offline; never blocks opening `.rsmstage` packs) plus manual **UPDATES** / **CHECK FOR UPDATES** triggers in the top bar and About dialog.
- **Strict HTTPS allowlist & cryptographic verification:** Enforces `https://rallystudiomaker.com/` only in production with WinHTTP redirects disabled (`WINHTTP_OPTION_REDIRECT_POLICY_NEVER`; loopback `http://127.0.0.1:`/`localhost:` permitted only when `RSM_MANAGER_UPDATE_URL` starts with a loopback URL). Verifies detached Ed25519 `manager-latest.json.sig` against official trusted public keys (with offline `rsm-packer sign-manifest` CLI support) and constant-time SHA-256 + `zip_bytes` before extracting, deleting temp files immediately on any mismatch.
- **Safe 1-click self-update with rollback:** Extracts into `<exe_dir>\.rsm_update_staging\` with strict zip-slip, symlink, and zip-bomb checks, validates Windows PE `MZ` headers on `rsm-manager.exe` (and optional `rsm-packer.exe`), verifies folder write access upfront (falling back cleanly to `https://rallystudiomaker.com/manager/` on read-only folders), and swaps via a UTF-8 env-parameterized hidden `.cmd` helper with locale-independent PID polling, `.old` backup + rollback, and clean timeout handling while preserving installed stages, settings, and verify cache.

### World Country Flags, Custom Regional Flags & Legacy `rsmtest` Isolation
- **11-table Zen IoStore registry engine (`rsm-registry`):** Expanded stock DataTable merging from 9 to 11 tables by adding `DT_Countries` (`SCHEMA_DT_COUNTRIES`) and `DT_CountryFlags` (`SCHEMA_SOFT_OBJ_ROW`), with verified bit-exact stock round-trip including wide UTF-16LE `FName` `T_CôteIvoire`.
- **All 197 built-in ACR world flags (`location.country_row`):** Optional case-insensitive lookup against live stock `DT_Countries` (normalizing all 15 stock casing anomalies automatically) writes `DT_TracksLocations[4]` (`Country`) independently of weather and surface presets.
- **Custom / regional flags (`location.custom_country`):** Supports cooked `100x75` BGRA8 (or DXT) regional flags under `/Game/RSM/<rally>/<stage>/UI/` or `/Game/RSM/<rally>/UI/`, registering matching rows into `DT_CountryFlags` and `DT_Countries` (`available_to_player` defaults to `false` / `PropValue::Zero`, matching stock `Wales`).
- **Legacy `rsmtest` isolation & multi-stage country fallback:** Prevented pre-0.1.4 `rally_id = "rsmtest"` packs (`location_id: None`) from coalescing with country-scoped `RsmTest<CC>` locations; multi-stage rallies prefer the group winner's country and fall back to the newest stage in the group declaring a country.
- **Sandbox hardening & static-CRT binaries:** Hard-rejects stock `/Game/Data/UITextures/...` custom flag paths, mutual-exclusivity violations, sandbox-escaping flag paths, missing or out-of-bounds (`[1 KiB, 256 KiB]`) flag `.uasset`s, and non-`Texture2D` Zen chunks; adds `DT_Countries` & `DT_CountryFlags` to foreign menu-table detection and ships `+crt-static` binaries with dynamic PE `VERSIONINFO` derived from `CARGO_PKG_VERSION`.

## [0.1.3] - 2026-12-17

### Performance & UX — Fast Pack Open and Drag-and-Drop
- **Non-blocking pack opening (`OpeningPack` screen):** Dropping or picking a `.rsmstage` pack now responds in the same frame (< 1 ms skeleton) instead of freezing the window during multi-gigabyte verification.
- **Instant pack peek (~1 ms):** Reads `manifest.json`, `menu_card.json`, and the stage card image directly from the ZIP central directory off the UI thread so stage title, rally, surface, length, version delta, and preview art appear immediately while the integrity check runs.
- **One-pass pipelined verification (~1.0 GB/s):** Overlaps disk reads and SHA-256 hashing on a helper thread (1 MiB chunks) and computes the inner payload check and outer trust-catalog hash in a single pass, cutting open time on 2.3–2.8 GB packs from ~9.1–25.4 s (frozen) down to ~2.2–2.7 s (live progress + speed).
- **Verified-pack preview cache (`verify_cache.json`):** Keyed by `(path, size, mtime, Manager version)` so re-opening the exact same unchanged pack opens its Action Preview in ~2 ms. Installing still always re-verifies the pack before writing anything to `~mods`.
- **Responsive drag-and-drop & cancellation:** Added a full-window drop-zone overlay, non-`.rsmstage` file filtering with a clear status note, plain-language pack error guidance alongside technical details, and instant `Esc` / `CANCEL` interruption (~6 ms).

## [0.1.2] - 2026-12-16

### Registry & Weather
- Copied `WeatherConfig` from the variant's `surface_template_row` (or explicit `weather_config_row`) during `rsm-registry` merge so tarmac stages built on gravel hosts receive matching weather presets instead of inheriting the base host's weather.
- Added support for mixed surface shares (`surface_shares`) and per-sector surfaces (`sector_surfaces`) from `menu_card.json`.

## [0.1.1] - 2026-12-15

### Initial Open-Source Release
- Portable Windows desktop GUI (`rsm-manager.exe`) and CLI packager (`rsm-packer.exe`) under the MIT license.
- Pure-Rust UE 5.6 Zen IoStore 9-table registry merger (`rsm-registry`), `.utoc`/`.ucas` sandbox verification, Ed25519 signature & TrustCatalog verification, Steam ACR auto-detection, live game lock, and crash-safe atomic install journal.

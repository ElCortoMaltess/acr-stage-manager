# Changelog

All notable changes to **RSM Stage Manager** are documented in this file.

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

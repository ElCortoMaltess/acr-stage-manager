# Real-Game Test Plan — RSM Stage Manager (20 Minutes)

**Rule:** Always keep **Assetto Corsa Rally (ACR)** **CLOSED** while installing, updating, or removing stages. Never edit `~mods` while ACR is running.

---

## Gate 0 — Multi-Stage Engine Check (Optional Baseline, ~5 min)

Before testing the GUI manager, confirm multi-stage + multi-rally loading works on your PC using the existing baseline checklist:
- Goal: Confirm ACR Free Practice loads multiple stages under one rally (`Rives d'Olt`) and a second rally (`TEST RALLY`) while stock Wales (`Hafren South 1/2` and `2/2`) remains intact.

---

## Test 1 — Launch, Auto-Detection, Fixed Ko-fi Block, and Game-Running Lock (~4 min)

1. Ensure ACR is **closed**.
2. Launch `target\release\rsm-manager.exe`.
3. Check the window:
   - Top bar shows `RSM STAGE MANAGER` and `ACR BUILD 26756580` (auto-detected from Steam).
   - Right dark rail shows **Storage** figures and the **Fixed RSM Start-Line Ko-fi Block** (`CREATED WITH RALLY STUDIO MAKER`, French tricolour bar, crisp QR code on white square, `BUY ME A COFFEE • HELP ME MAKE MORE STAGES`, `https://ko-fi.com/cortomaltess`).
   - Scan the QR code with a phone camera and confirm it opens `https://ko-fi.com/cortomaltess`.
   - If your existing `zz_aveyron_*` ES5 pack is in `~mods`, confirm it appears with a `LEGACY` badge.
4. Click **ABOUT** -> confirm version info, settings/logs path, `El Corto Maltese`, and zero personal email or surname. Press `Escape` to close.
5. **Game-running lock test:**
   - Start **Assetto Corsa Rally**.
   - Return to `rsm-manager.exe` and press `F5` (or wait 2 seconds).
   - Confirm the top Ink-and-Yellow banner appears: **`ASSETTO CORSA RALLY IS RUNNING`** and `ADD STAGE` / `REMOVE` buttons are disabled.
   - Close **Assetto Corsa Rally**, press `F5`, and confirm the banner clears and buttons re-enable.

---

## Test 2 — Install Multi-Stage + Multi-Rally Packs & Drive In-Game (~8 min)

1. With ACR **closed**, drag and drop your `.rsmstage` pack for **Stage 1 (ES5 Bozouls, Rives d'Olt)** onto `rsm-manager.exe` (or click **ADD STAGE** / `Ctrl+O`).
   - If legacy `zz_aveyron_*` files are present and the pack declares `legacy_replaces`, confirm the inline **Action Preview** shows **MIGRATE & INSTALL**, lists the exact legacy files to delete and new `zz_rsm_*` files to write, and displays free disk space.
   - Click **INSTALL** (or **MIGRATE & INSTALL**) and wait for completion.
2. Drag and drop **Stage 2** (second stage in **Rives d'Olt**) -> review Action Preview -> click **INSTALL**.
3. Drag and drop **Stage 3** (stage in a **second rally**) -> review Action Preview -> click **INSTALL**.
4. Check `<ACR_DIR>\acr\Content\Paks\~mods`:
   - Confirm ONLY `.pak`, `.utoc`, and `.ucas` files exist (no stray `.json` or `.rsm_tmp_*` files).
   - Confirm a single `zz_rsm_registry_P.{pak,utoc,ucas}` exists.
5. Launch **Assetto Corsa Rally** -> **Racing > Free Practice > Location List**:
   - Confirm **Rives d'Olt** lists both Stage 1 and Stage 2.
   - Confirm the **second rally** appears with Stage 3.
   - Confirm **Wales** still lists `Hafren South 1/2` and `2/2`, and all other stock locations are unchanged.
   - Load and drive at least **200 m** on Stage 1, Stage 2, Stage 3, and stock **Hafren South 1/2**.
   - Note any crash (logs are in `%LOCALAPPDATA%\acr\Saved\Logs\`).

---

## Test 3 — Clean Removal & Stock Restoration (~3 min)

1. Close **Assetto Corsa Rally**.
2. In `rsm-manager.exe`, click **REMOVE** on Stage 3 -> review Action Preview -> click **REMOVE**.
3. Click **REMOVE** on Stage 2 -> review Action Preview -> click **REMOVE**.
4. Click **REMOVE** on Stage 1 (last stage) -> confirm Action Preview lists both the stage files AND `zz_rsm_registry_P.{pak,utoc,ucas}` for deletion -> click **REMOVE**.
5. Confirm `rsm-manager.exe` shows the **NO STAGES INSTALLED** empty state.
6. Check `<ACR_DIR>\acr\Content\Paks\~mods`:
   - Confirm `zz_rsm_registry_P.*` and all `zz_rsm_*` files are completely gone.
   - Confirm any unrelated non-RSM mods you had before Test 1 are untouched.
7. Optionally launch ACR Free Practice to confirm stock menus match a clean game install.

---

## Sign-Off Table

| Step | Check | Result (PASS / FAIL) | Notes |
|---|---|---|---|
| Gate 0 | Baseline multi-stage + multi-rally test (`TEST_STEPS.md`) | | |
| Test 1a | ACR auto-detected, build ID shown, About clean | | |
| Test 1b | Fixed RSM + Ko-fi QR scans to `https://ko-fi.com/cortomaltess` | | |
| Test 1c | Game-running lock disables writes while ACR is open | | |
| Test 2a | Install 3 stages across 2 rallies via Action Preview | | |
| Test 2b | All 3 custom stages + stock Hafren South 1/2 load & drive 200 m | | |
| Test 3 | Remove all stages -> `zz_rsm_registry_P.*` deleted, `~mods` clean | | |

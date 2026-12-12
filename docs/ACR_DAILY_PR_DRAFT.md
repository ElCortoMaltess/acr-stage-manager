# Upstream PR Draft — `khanhonthetrack/acr-daily`: Native RSM Stage Manager Interop

**Target repository:** `khanhonthetrack/acr-daily`  
**Scope:** ~30-line additive PR enabling zero-conflict, plug-and-play interoperability with Rally Studio Maker (RSM) multi-stage packs (`zz_rsm_<rally>_<stage>_P` + `zz_rsm_registry_P`).  
**Breaking changes:** None (purely additive; all existing ACR Daily mods, stock stages, and third-party packs behave identically).

---

## 1. Summary & Motivation

RSM Stage Manager builds a pure-DataTable merged registry (`zz_rsm_registry_P.{pak,utoc,ucas}`, plain `_P` priority = `+100`) covering all 9 ACR menu/calendar/loading DataTables and keeps every stage's cooked assets and UI textures strictly isolated inside its own `zz_rsm_<rally>_<stage>_P` pack under `/Game/RSM/<Rally>/<Stage>/...`.

Because ACR Daily's merged stage list (`zz_acrdaily_stagelist_9_P`, `_9_P` priority = `+1009`) mounts at a higher pak priority than `zz_rsm_registry_P` (`+100`), both tools cooperate cleanly as long as:
1. RSM Stage Manager recognizes `zz_acrdaily_stagelist_9_P` as a cooperative higher-priority merger (never blocking or deleting it, and reminding players to refresh/sync ACR Daily after changing RSM stages) — **already implemented in RSM Stage Manager**.
2. ACR Daily recognizes RSM stage packs (`zz_rsm_*`) and RSM variant/calendar row conventions (`Rsm<Rally><Stage>FullForward`, `<LocRow>Weekend{Short,Medium,Long}`) during stage-list merging and stage switching — **covered by this ~30-line PR**.

---

## 2. RSM Naming & DataTable Contract

| Artifact | Convention | Notes |
|---|---|---|
| Stage pack triplet | `zz_rsm_<rally>_<stage>_P.{pak,utoc,ucas}` | Isolated under `/Game/RSM/<Rally>/<Stage>/...`; zero stock chunk overlaps |
| RSM registry triplet | `zz_rsm_registry_P.{pak,utoc,ucas}` | Plain `_P` (`+100`); pure DataTables only (9 tables, zero UI textures) |
| Track / Level row | `Rsm<Rally><Stage>` | `DT_Tracks` row name == `DT_Levels` row name == UE world asset name; `RaceEventTypes` includes `FreePractice`, `Rally`, `TimeAttack` |
| Variant row | `Rsm<Rally><Stage>FullForward` | Surface & tyre compounds cloned from stock template (`tarmac` / `gravel` / `snow`) |
| Weekend calendars | `<LocRow>WeekendShort`, `<LocRow>WeekendMedium`, `<LocRow>WeekendLong` | Generated in `DT_RallyWeekendCalendarPreset`, referencing **only** that location's installed variants (prevents tyre allocation crashes) |
| Loading screens | `DT_LoadingScreen` row `<TrackRow>` | `MapName == <TrackRow>`; references stage's own texture or surface-matched stock fallback |

---

## 3. Proposed ~30-Line Patch (`khanhonthetrack/acr-daily`)

### 3.1 `stagelist` — Scan `zz_rsm_registry_P` / `zz_rsm_` Packs & Priority Ordering (`stagelist.FIRST`)

1. Include `zz_rsm_registry_P` (alongside other supported custom stage registries) in `stagelist.FIRST` so ACR Daily reads custom RSM rows from all 9 DataTables before merging into `zz_acrdaily_stagelist_9_P`:

```diff
--- a/stagelist.py
+++ b/stagelist.py
@@ -12,6 +12,7 @@ FIRST = [
     "pakchunk99-WrcgTables_P",
     "pakchunk99-SandoRegistry_2_P",
     "zz_acrxs_registry_P",
+    "zz_rsm_registry_P",
 ]
 
@@ -44,6 +45,10 @@ def is_custom_stage_pak(stem: str) -> bool:
     lower = stem.lower()
     if lower.startswith("zz_rsm_") and lower != "zz_rsm_registry_p":
         return True
+    # Stage payload packs carry cooked levels/UI only; DataTables live in zz_rsm_registry_P.
+    if lower == "zz_rsm_registry_p":
+        return True
```

2. Ensure `stagelist` merges **`DT_RallyWeekendCalendarPreset`** and **`DT_LoadingScreen`** alongside the 7 track-selection tables, using a **generic lookup** rather than a hardcoded stock-location dictionary:

```diff
--- a/stagelist.py
+++ b/stagelist.py
@@ -88,6 +93,24 @@ TABLES_TO_MERGE = [
     "acr/Content/Data/Database/Main/TrackSelection/DT_TracksTextures.uasset",
     "acr/Content/Data/Database/Main/TrackSelection/DT_TracksLocationsLogos.uasset",
     "acr/Content/Data/Database/Main/TrackSelection/DT_TracksLocationsBackgrounds.uasset",
+    "acr/Content/Data/Database/Main/Common/DT_RallyWeekendCalendarPreset.uasset",
+    "acr/Content/Data/UI/Datatable/DT_LoadingScreen.uasset",
 ]
+
+def lookup_weekend_calendars(calendar_table: dict, location_row: str) -> list[str]:
+    """Generic DT_RallyWeekendCalendarPreset lookup by Location.Row (works for stock & custom rallies)."""
+    matched = [
+        row_name
+        for row_name, row in calendar_table.items()
+        if row.get("Location", {}).get("Row", "").lower() == location_row.lower()
+    ]
+    if matched:
+        return matched
+    # Fallback convention used by stock & RSM: <LocRow>Weekend{Short,Medium,Long}
+    return [
+        f"{location_row}Weekend{suffix}"
+        for suffix in ("Short", "Medium", "Long")
+        if f"{location_row}Weekend{suffix}" in calendar_table
+    ]
```

### 3.2 `stageswitch` — Recognize `Rsm<Rally><Stage>FullForward` in `stageswitch.GROUPS`

Register an RSM group rule in `stageswitch.GROUPS` so ACR Daily's stage switcher detects, groups, and launches any installed RSM stage automatically without per-stage hardcoding:

```diff
--- a/stageswitch.py
+++ b/stageswitch.py
@@ -20,6 +20,14 @@ GROUPS = {
     "wales":    {"prefix": "Weles", "pak_prefix": "pakchunk"},
     "alsace":   {"prefix": "Alsace", "pak_prefix": "pakchunk"},
+    "rsm": {
+        "label": "RSM Custom Stages",
+        "pak_prefix": "zz_rsm_",
+        "registry_pak": "zz_rsm_registry_P",
+        # Matches Rsm<Rally><Stage>FullForward (and optional Reverse/Cut variants)
+        "variant_pattern": r"^Rsm(?P<rally>[A-Za-z0-9]+?)(?P<stage>[A-Za-z0-9]+)(FullForward|FullReverse)$",
+    },
 }
```

---

## 4. Why This Works Without Fragile Hardcoding

1. **Zero per-stage PR churn:** Any new tarmac, gravel, or snow stage built with Rally Studio Maker (`zz_rsm_<rally>_<stage>_P` + `Rsm<Rally><Stage>FullForward`) is picked up automatically on the next ACR Daily Refresh/Sync.
2. **No Rally Weekend crashes:** Because RSM generates `<LocRow>WeekendShort`, `<LocRow>WeekendMedium`, and `<LocRow>WeekendLong` referencing strictly that location's installed variants (with surface-matched `TireCompoundsSets` and `WeatherOptions`), merging `DT_RallyWeekendCalendarPreset` via generic `Location.Row` lookup keeps Rally Weekend tyre allocation valid for both single-stage and multi-stage custom rallies.
3. **Clean priority layering:**
   - Stock `pakchunk1-Windows`: priority `0`
   - `zz_rsm_registry_P`: priority `+100` (plain `_P`, pure DataTables)
   - `zz_acrdaily_stagelist_9_P`: priority `+1009` (merges stock + RSM + other ACR Daily stages cleanly on top)
4. **Clean uninstall:** When the last RSM stage is removed, RSM Stage Manager deletes `zz_rsm_registry_P.*` while leaving `zz_acrdaily_stagelist_9_P.*` untouched; running ACR Daily Refresh/Sync immediately returns the merged stage list to the remaining non-RSM stages.

---

## 5. Verification Checklist for Upstream PR

- [ ] Install 1 tarmac RSM rally (2 stages) + 1 gravel RSM rally (1 stage) via RSM Stage Manager while `zz_acrdaily_stagelist_9_P` is present in `~mods` -> confirm RSM does not block or delete ACR Daily and displays the refresh notice.
- [ ] Run ACR Daily Refresh/Sync -> confirm `zz_acrdaily_stagelist_9_P` merges all 9 DataTables including `Rsm<Rally><Stage>FullForward` variants, `DT_RallyWeekendCalendarPreset` rows, and `DT_LoadingScreen` rows.
- [ ] Launch ACR -> confirm Free Practice, Time Attack, and Rally Weekend load and launch custom tarmac & gravel stages with correct tyre compounds and zero crashes.
- [ ] Switch stages via `stageswitch` using the `"rsm"` group -> confirm `Rsm<Rally><Stage>FullForward` entries resolve cleanly.
- [ ] Remove all RSM stages in RSM Stage Manager and refresh ACR Daily -> confirm clean return to stock + non-RSM stages.

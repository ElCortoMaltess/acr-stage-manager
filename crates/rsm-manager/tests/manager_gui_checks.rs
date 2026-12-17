use std::path::Path;
use std::process::Command;

use rsm_core::fixed_block::{CREATOR_LINE, KOFI_QR_PNG, KOFI_URL};
use tempfile::TempDir;

fn rsm_manager_exe() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_rsm-manager"))
}

fn decode_qr_from_png(path: &Path) -> String {
    let img = image::open(path)
        .unwrap_or_else(|e| panic!("failed to open {}: {e}", path.display()))
        .to_luma8();

    let try_decode = |luma: image::GrayImage| -> Option<String> {
        let mut prepared = rqrr::PreparedImage::prepare(luma);
        for grid in prepared.detect_grids() {
            if let Ok((_meta, content)) = grid.decode() {
                return Some(content);
            }
        }
        None
    };

    if let Some(content) = try_decode(img.clone()) {
        return content;
    }

    // Fallback: crop the right-hand utility rail (untouched rendered pixels) so rqrr's
    // row-based adaptive threshold isn't skewed by the wide dark-theme stage list.
    let rail_w = 260.min(img.width());
    let rail_x = img.width() - rail_w;
    let rail = image::imageops::crop_imm(&img, rail_x, 0, rail_w, img.height()).to_image();
    if let Some(content) = try_decode(rail) {
        return content;
    }

    panic!(
        "no decodable QR code found in rendered screenshot {}",
        path.display()
    )
}

#[test]
fn headless_render_all_17_states_and_decode_kofi_qr() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path();

    let status = Command::new(rsm_manager_exe())
        .arg("--render-states")
        .arg(out_dir)
        .status()
        .expect("failed to execute rsm-manager --render-states");
    assert!(status.success(), "rsm-manager --render-states failed");

    let expected_files = [
        "01_first_start.png",
        "02_game_not_found.png",
        "03_game_running.png",
        "04_empty_no_stages.png",
        "05_one_stage.png",
        "06_many_stages_grouped.png",
        "07_action_preview.png",
        "08_working_progress.png",
        "09_journal_recovery.png",
        "10_update_available.png",
        "11_error_no_disk_space.png",
        "12_error_broken_pack.png",
        "13_error_mod_conflict.png",
        "14_error_unsupported_game_version.png",
        "15_offline_mode.png",
        "16_about_box.png",
        "17_self_check_failed.png",
        "18_legacy_mod_detected.png",
        "19_v3_security_and_foreign.png",
        "20_draft_preview.png",
        "22_catalog_browser.png",
        "23_low_accuracy_terrain.png",
        "24_opening_skeleton.png",
        "25_opening_checking_new.png",
        "26_opening_checking_update.png",
        "27_opening_checking_older.png",
        "28_drop_hover.png",
        "29_drop_hover_not_a_pack.png",
        "30_broken_pack_incomplete.png",
    ];
    for name in expected_files {
        let p = out_dir.join(name);
        assert!(p.exists(), "missing rendered state screenshot: {name}");
        let (w, h) = image::image_dimensions(&p).unwrap();
        assert_eq!((w, h), (1200, 760), "unexpected dimensions on {name}");
    }

    // Prove compact 99x99 QR code in rendered screenshots still decodes cleanly to https://ko-fi.com/cortomaltess
    let decoded_many = decode_qr_from_png(&out_dir.join("06_many_stages_grouped.png"));
    assert_eq!(decoded_many, KOFI_URL);

    let decoded_empty = decode_qr_from_png(&out_dir.join("04_empty_no_stages.png"));
    assert_eq!(decoded_empty, KOFI_URL);

    let decoded_legacy = decode_qr_from_png(&out_dir.join("18_legacy_mod_detected.png"));
    assert_eq!(decoded_legacy, KOFI_URL);

    let decoded_v3 = decode_qr_from_png(&out_dir.join("19_v3_security_and_foreign.png"));
    assert_eq!(decoded_v3, KOFI_URL);

    let decoded_draft = decode_qr_from_png(&out_dir.join("20_draft_preview.png"));
    assert_eq!(decoded_draft, KOFI_URL);

    let decoded_catalog = decode_qr_from_png(&out_dir.join("22_catalog_browser.png"));
    assert_eq!(decoded_catalog, KOFI_URL);

    let decoded_terrain = decode_qr_from_png(&out_dir.join("23_low_accuracy_terrain.png"));
    assert_eq!(decoded_terrain, KOFI_URL);

    // Compact viewport checks (1180x680 and 1024x640): verify dimensions + scannable QR
    for (name, dims) in [
        ("07_action_preview_1180x680.png", (1180, 680)),
        ("07_action_preview_1024x640.png", (1024, 640)),
        ("19_v3_security_and_foreign_1180x680.png", (1180, 680)),
    ] {
        let p = out_dir.join(name);
        assert!(p.exists(), "missing compact viewport screenshot: {name}");
        assert_eq!(image::image_dimensions(&p).unwrap(), dims);
        let decoded = decode_qr_from_png(&p);
        assert_eq!(decoded, KOFI_URL);
    }
}

#[test]
fn cli_self_check_succeeds_and_allows_open_source_customization() {
    let tmp = TempDir::new().unwrap();
    let orig_bytes = std::fs::read(rsm_manager_exe()).unwrap();

    // 1. Clean binary passes --self-check
    let clean_copy = tmp.path().join("rsm-manager-clean.exe");
    std::fs::write(&clean_copy, &orig_bytes).unwrap();
    let clean_status = Command::new(&clean_copy)
        .arg("--self-check")
        .status()
        .unwrap();
    assert!(clean_status.success(), "clean binary must pass --self-check");

    // 2. Modifying embedded kofi_qr.png or attribution text must NOT hard-lock open-source builds
    let qr_pos = orig_bytes
        .windows(KOFI_QR_PNG.len())
        .position(|w| w == KOFI_QR_PNG)
        .expect("embedded kofi_qr.png bytes must be present in binary");
    let mut qr_custom = orig_bytes.clone();
    qr_custom[qr_pos + 16] ^= 0xFF;
    let qr_custom_exe = tmp.path().join("rsm-manager-qr-custom.exe");
    std::fs::write(&qr_custom_exe, &qr_custom).unwrap();
    let qr_status = Command::new(&qr_custom_exe)
        .arg("--self-check")
        .status()
        .unwrap();
    assert!(
        qr_status.success(),
        "open-source build with modified QR asset must NOT trigger a startup hard-lock"
    );

    let text_needle = CREATOR_LINE.as_bytes();
    let text_pos = orig_bytes
        .windows(text_needle.len())
        .position(|w| w == text_needle)
        .expect("embedded CREATOR_LINE must be present in binary");
    let mut text_custom = orig_bytes;
    text_custom[text_pos] ^= 0x01;
    let text_custom_exe = tmp.path().join("rsm-manager-text-custom.exe");
    std::fs::write(&text_custom_exe, &text_custom).unwrap();
    let text_status = Command::new(&text_custom_exe)
        .arg("--self-check")
        .status()
        .unwrap();
    assert!(
        text_status.success(),
        "open-source build with modified attribution text must NOT trigger a startup hard-lock"
    );
}

#[test]
fn cli_rejects_invalid_deep_link_uri_without_launching_gui() {
    let bad_uris = [
        "rsm-manager://install/../etc/passwd",
        "rsm-manager://install/UPPERCASE",
        "rsm-manager://install/bad?query=1",
        "https://rallystudiomaker.com/install/es5",
    ];
    for uri in bad_uris {
        let output = Command::new(rsm_manager_exe())
            .arg("--uri")
            .arg(uri)
            .output()
            .expect("failed to execute rsm-manager --uri");
        assert!(
            !output.status.success(),
            "invalid deep-link '{uri}' must exit non-zero"
        );
    }
}

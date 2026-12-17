//! 0.1.3 "fast open" proofs: quick peek, one-pass background check with progress + cancel,
//! damaged / incomplete packs still rejected, verified-pack cache keyed by (path, size, time).

#[path = "support/pack_builder.rs"]
mod pack_builder;

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rsm_core::manager::{inspect_pack_file, StageManager};
use rsm_core::pack::{
    hash_file, hash_file_with_progress, peek_rsmstage, validate_rsmstage,
    validate_rsmstage_with_progress, ValidateOptions,
};
use rsm_core::verify_cache::{PackFingerprint, VerifyCache};
use rsm_core::RsmError;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

fn build(work: &Path, stage_id: &str, payload: usize) -> PathBuf {
    pack_builder::build_test_rsmstage(
        work,
        "rsmtestrally",
        stage_id,
        "b3-20261217-1200",
        "RsmTestRally",
        "RSM Test Rally",
        &format!("RsmTest{stage_id}"),
        "Fast Open Test",
        None,
        payload,
    )
}

/// Big enough that the .ucas spans several 1 MiB pipeline chunks.
const MULTI_CHUNK: usize = 3 * 1024 * 1024 + 12345;

fn manager_in(tmp: &TempDir) -> StageManager {
    let paks = tmp.path().join("Paks");
    let mods = paks.join("~mods");
    fs::create_dir_all(&mods).unwrap();
    let state = tmp.path().join("state");
    fs::create_dir_all(&state).unwrap();
    StageManager::new(paks, mods, state)
}

#[test]
fn pipelined_hash_equals_plain_sha256() {
    let tmp = TempDir::new().unwrap();
    let p = tmp.path().join("blob.bin");
    let data: Vec<u8> = (0..(5 * 1024 * 1024 + 777)).map(|i| (i * 31 % 253) as u8).collect();
    fs::write(&p, &data).unwrap();
    let want = hex::encode(Sha256::digest(&data));
    let mut seen = 0u64;
    let (n, got) = hash_file_with_progress(&p, |k| {
        seen += k;
        true
    })
    .unwrap();
    assert_eq!(n, data.len() as u64);
    assert_eq!(seen, data.len() as u64);
    assert_eq!(got, want);
    assert_eq!(hash_file(&p).unwrap().1, want);
    // empty file
    let e = tmp.path().join("empty.bin");
    fs::write(&e, b"").unwrap();
    assert_eq!(hash_file(&e).unwrap(), (0, hex::encode(Sha256::digest(b""))));
}

#[test]
fn peek_reads_card_without_full_check_and_matches_validation() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "peekstage", MULTI_CHUNK);
    let peek = peek_rsmstage(&pack).unwrap();
    let full = validate_rsmstage(&pack).unwrap();
    assert_eq!(peek.manifest, full.manifest);
    assert_eq!(peek.file_size, fs::metadata(&pack).unwrap().len());
    assert!(peek.menu_card.is_some());
    assert_eq!(
        peek.card_image.as_deref(),
        Some(&b"\x89PNG\r\n\x1a\nFAKE_COVER"[..]),
        "first media picture is returned"
    );
    assert!(!peek.has_signature);
}

#[test]
fn inspect_is_one_pass_with_monotonic_progress_and_same_result_as_before() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "inspstage", MULTI_CHUNK);
    let calls: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
    let insp = inspect_pack_file(&pack, &|d, t| {
        calls.lock().unwrap().push((d, t));
        true
    })
    .unwrap();
    let calls = calls.into_inner().unwrap();
    let size = fs::metadata(&pack).unwrap().len();
    assert!(calls.len() >= 3, "progress is reported during the check: {calls:?}");
    assert!(calls.iter().all(|&(d, t)| t == size && d <= t));
    // Reported value is the slower of two threads: never above total, ends at total.
    assert_eq!(calls.iter().map(|c| c.0).max().unwrap(), size);

    // Same verdict and data as the old two-call path.
    let old = validate_rsmstage(&pack).unwrap();
    assert_eq!(insp.validated.manifest, old.manifest);
    assert_eq!(insp.validated.utoc_files_checked, old.utoc_files_checked);
    assert_eq!(insp.validated.total_payload_bytes, old.total_payload_bytes);
    assert_eq!(insp.outer_sha256, hash_file(&pack).unwrap().1);
    assert_eq!(insp.file_size, size);

    let mgr = manager_in(&tmp);
    let a = mgr.preview_install(&pack).unwrap();
    let b = mgr.preview_install_from_inspected(&insp).unwrap();
    assert_eq!(a.operation, b.operation);
    assert_eq!(a.files_to_add, b.files_to_add);
    assert_eq!(a.files_to_replace, b.files_to_replace);
    assert_eq!(a.required_bytes, b.required_bytes);
    assert_eq!(a.signature_status, b.signature_status);
}

#[test]
fn cancel_stops_the_check_with_cancelled() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "cancelstage", MULTI_CHUNK);
    // cancel at the very first callback
    let r = validate_rsmstage_with_progress(&pack, ValidateOptions::default(), &|_, _| false);
    assert!(matches!(r, Err(RsmError::Cancelled)), "{r:?}");
    // cancel in the middle of the big file
    let r = inspect_pack_file(&pack, &|d, t| d < t / 3);
    assert!(matches!(r, Err(RsmError::Cancelled)), "{r:?}");
    // a cancelled check never counts as a pass: run again fully -> ok
    assert!(inspect_pack_file(&pack, &|_, _| true).is_ok());
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

#[test]
fn damaged_pack_still_rejected_but_card_shows_first() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "damagedstage", MULTI_CHUNK);
    // Flip one byte deep inside the stage payload filler (inside the .ucas member).
    let mut bytes = fs::read(&pack).unwrap();
    let marker = b"STAGE_zz_rsm_rsmtestrally_damagedstage_P";
    let at = find_subslice(&bytes, marker).expect("payload marker") + marker.len() + 2_000_000;
    bytes[at] ^= 0xFF;
    let bad = tmp.path().join("damaged.rsmstage");
    fs::write(&bad, &bytes).unwrap();

    assert!(peek_rsmstage(&bad).is_ok(), "quick look does not read the big member");
    let err = inspect_pack_file(&bad, &|_, _| true).unwrap_err();
    assert!(!matches!(err, RsmError::Cancelled));
    let msg = err.to_string().to_ascii_lowercase();
    assert!(
        msg.contains("integrity") || msg.contains("checksum"),
        "damaged payload must fail the hash / CRC check: {msg}"
    );
    // the old entry point rejects it too
    assert!(validate_rsmstage(&bad).is_err());
    // and the install path refuses it before touching ~mods
    let mgr = manager_in(&tmp);
    assert!(mgr.preview_install(&bad).is_err());
}

fn copy_zip_without(src: &Path, dst: &Path, skip: &dyn Fn(&str) -> bool) {
    let mut ar = zip::ZipArchive::new(fs::File::open(src).unwrap()).unwrap();
    let mut w = zip::ZipWriter::new(fs::File::create(dst).unwrap());
    for i in 0..ar.len() {
        let f = ar.by_index_raw(i).unwrap();
        if skip(f.name()) {
            continue;
        }
        w.raw_copy_file(f).unwrap();
    }
    w.finish().unwrap();
}

#[test]
fn pack_with_missing_member_is_rejected() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "missingstage", 0);

    let no_ucas = tmp.path().join("no_ucas.rsmstage");
    copy_zip_without(&pack, &no_ucas, &|n| n.ends_with(".ucas"));
    let err = inspect_pack_file(&no_ucas, &|_, _| true).unwrap_err();
    assert!(matches!(err, RsmError::ArchiveMismatch(_)), "{err:?}");

    let no_manifest = tmp.path().join("no_manifest.rsmstage");
    copy_zip_without(&pack, &no_manifest, &|n| n == "manifest.json");
    let err = peek_rsmstage(&no_manifest).unwrap_err();
    assert!(matches!(err, RsmError::InvalidManifest(_)), "{err:?}");
    assert!(inspect_pack_file(&no_manifest, &|_, _| true).is_err());

    // truncated download: cut the file in half
    let mut half = Vec::new();
    fs::File::open(&pack).unwrap().read_to_end(&mut half).unwrap();
    half.truncate(half.len() / 2);
    let cut = tmp.path().join("cut.rsmstage");
    fs::write(&cut, &half).unwrap();
    assert!(peek_rsmstage(&cut).is_err());
    assert!(inspect_pack_file(&cut, &|_, _| true).is_err());
}

#[test]
fn verify_cache_hits_only_for_the_same_unchanged_file() {
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "cachestage", 0);
    let cache = VerifyCache::new(&tmp.path().join("cache"));
    let fp = PackFingerprint::of(&pack).unwrap();
    assert!(cache.lookup(&fp).is_none());
    let insp = inspect_pack_file(&pack, &|_, _| true).unwrap();
    assert!(cache.store(&pack, &fp, &insp).unwrap());
    let hit = cache.lookup(&PackFingerprint::of(&pack).unwrap()).expect("hit");
    assert_eq!(hit.outer_sha256, insp.outer_sha256);
    assert_eq!(hit.validated.manifest, insp.validated.manifest);

    // Changed file (size differs) -> miss.
    let mut f = fs::OpenOptions::new().append(true).open(&pack).unwrap();
    f.write_all(b"x").unwrap();
    drop(f);
    assert!(cache.lookup(&PackFingerprint::of(&pack).unwrap()).is_none());

    // File changed DURING the check -> not stored.
    let fp_old = fp.clone();
    assert!(!cache.store(&pack, &fp_old, &insp).unwrap());

    // Same size, different modified time -> miss.
    let pack2 = build(tmp.path(), "cachestage2", 0);
    let fp2 = PackFingerprint::of(&pack2).unwrap();
    let insp2 = inspect_pack_file(&pack2, &|_, _| true).unwrap();
    assert!(cache.store(&pack2, &fp2, &insp2).unwrap());
    let f = fs::OpenOptions::new().write(true).open(&pack2).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    drop(f);
    assert!(cache.lookup(&PackFingerprint::of(&pack2).unwrap()).is_none());

    // Garbage cache file -> treated as empty, never a crash.
    fs::write(tmp.path().join("cache").join("verify_cache.json"), b"{not json").unwrap();
    assert!(cache.lookup(&fp2).is_none());

    // Keeps at most VERIFY_CACHE_MAX_ENTRIES.
    let one = tmp.path().join("one.rsmstage");
    for i in 0..(rsm_core::verify_cache::VERIFY_CACHE_MAX_ENTRIES + 3) {
        let p = tmp.path().join(format!("copy{i}.rsmstage"));
        fs::copy(&pack2, &p).unwrap();
        let fpi = PackFingerprint::of(&p).unwrap();
        cache.store(&p, &fpi, &insp2).unwrap();
        if i == 0 {
            fs::copy(&p, &one).unwrap();
        }
    }
    let raw = fs::read_to_string(tmp.path().join("cache").join("verify_cache.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(
        v["entries"].as_array().unwrap().len(),
        rsm_core::verify_cache::VERIFY_CACHE_MAX_ENTRIES
    );
}

#[test]
fn install_still_rechecks_a_pack_changed_after_preview() {
    // The cache / preview never replace the check right before writing: a pack damaged after a
    // clean preview is refused by install_stage before anything is written.
    let tmp = TempDir::new().unwrap();
    let pack = build(tmp.path(), "recheckstage", 0);
    let mgr = manager_in(&tmp).without_live_game_lock();
    assert!(mgr.preview_install(&pack).is_ok());
    let mut f = fs::OpenOptions::new().read(true).write(true).open(&pack).unwrap();
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).unwrap();
    let marker = b"STAGE_zz_rsm_rsmtestrally_recheckstage_P";
    let at = find_subslice(&bytes, marker).unwrap();
    f.seek(SeekFrom::Start(at as u64)).unwrap();
    f.write_all(b"X").unwrap();
    drop(f);
    let err = mgr.install_stage(&pack).unwrap_err();
    assert!(!matches!(err, RsmError::Cancelled), "{err:?}");
    let mods: Vec<_> = fs::read_dir(tmp.path().join("Paks").join("~mods"))
        .unwrap()
        .collect();
    assert!(mods.is_empty(), "nothing written to ~mods");
}

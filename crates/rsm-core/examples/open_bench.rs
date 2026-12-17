//! Timing probe for "open / drop a .rsmstage": measures every step the Manager runs
//! between the drop and the Action Preview. Read-only on the pack.
//!
//! usage: open_bench <pack.rsmstage> <empty_state_dir> [--before] [--after]

use std::path::{Path, PathBuf};
use std::time::Instant;

use rsm_core::manager::StageManager;
use rsm_core::pack::{
    hash_file, read_contact_sheet_from_rsmstage, read_manifest_from_rsmstage,
    read_menu_card_from_rsmstage, validate_rsmstage,
};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let pack = PathBuf::from(&args[1]);
    let state = PathBuf::from(&args[2]);
    let mode_after = args.iter().any(|a| a == "--after");
    let paks = state.join("Paks");
    let mods = paks.join("~mods");
    std::fs::create_dir_all(&mods).unwrap();
    let size = std::fs::metadata(&pack).unwrap().len();
    println!("pack {} ({:.2} GB)", pack.file_name().unwrap().to_string_lossy(), size as f64 / 1e9);
    let has_trust = state.join("trust").join("catalog.json").exists();
    println!("trust catalog cached: {has_trust}");

    if !mode_after {
        before(&pack, &paks, &mods, &state, size);
    } else {
        after(&pack, &paks, &mods, &state, size);
    }
}

fn before(pack: &Path, paks: &Path, mods: &Path, state: &Path, size: u64) {
    let t0 = Instant::now();
    let t = Instant::now();
    let m = read_manifest_from_rsmstage(pack).unwrap();
    println!("| central dir + manifest.json (read_manifest_from_rsmstage) | {:.1} ms | {}", ms(t), m.stage_name);
    let t = Instant::now();
    let v = validate_rsmstage(pack).unwrap();
    let d = ms(t);
    println!(
        "| validate_rsmstage (full SHA-256 + sandbox) | {:.0} ms | {:.0} MB/s",
        d,
        size as f64 / 1e6 / (d / 1000.0)
    );
    let mgr = StageManager::new(paks.to_path_buf(), mods.to_path_buf(), state.to_path_buf());
    let t = Instant::now();
    let p = mgr.preview_install(pack).unwrap();
    println!(
        "| preview_install (validates again + outer hash if trust catalog) | {:.0} ms | op={:?}",
        ms(t),
        p.operation
    );
    let t = Instant::now();
    let c = read_menu_card_from_rsmstage(pack).unwrap();
    println!("| read_menu_card_from_rsmstage | {:.1} ms | card={}", ms(t), c.is_some());
    let t = Instant::now();
    let cs = if v.has_contact_sheet { read_contact_sheet_from_rsmstage(pack).unwrap() } else { None };
    println!("| read_contact_sheet | {:.1} ms | {}", ms(t), cs.is_some());
    println!("| TOTAL UI thread blocked before anything new shows | {:.0} ms |", ms(t0));
    let t = Instant::now();
    let (_, h) = hash_file(pack).unwrap();
    println!("| (info) hash_file outer alone | {:.0} ms | {}", ms(t), &h[..12]);
}

fn after(pack: &Path, paks: &Path, mods: &Path, state: &Path, _size: u64) {
    use rsm_core::pack::peek_rsmstage;
    use rsm_core::verify_cache::{PackFingerprint, VerifyCache};
    use std::sync::Mutex;
    let cache_dir = state.join("cache_bench");
    let _ = std::fs::remove_dir_all(&cache_dir);
    let cache = VerifyCache::new(&cache_dir);
    let mgr = StageManager::new(paks.to_path_buf(), mods.to_path_buf(), state.to_path_buf());

    let t0 = Instant::now();
    let fp = PackFingerprint::of(pack).unwrap();
    println!("| file name + size + fingerprint (skeleton can show) | {:.1} ms |", ms(t0));
    let t = Instant::now();
    let peek = peek_rsmstage(pack).unwrap();
    println!(
        "| peek: central dir + manifest + menu_card + card.png ({} B) | {:.1} ms | {}",
        peek.card_image.as_ref().map(|b| b.len()).unwrap_or(0),
        ms(t),
        peek.manifest.stage_name
    );
    println!("| => real card data ready after | {:.1} ms |", ms(t0));
    let t = Instant::now();
    let marks: Mutex<Vec<(f64, u64)>> = Mutex::new(Vec::new());
    let insp = mgr
        .inspect_pack(pack, &|d, tot| {
            let mut m = marks.lock().unwrap();
            if m.last().map(|l| t.elapsed().as_secs_f64() * 1000.0 - l.0 > 500.0).unwrap_or(true) {
                m.push((t.elapsed().as_secs_f64() * 1000.0, d * 100 / tot.max(1)));
            }
            true
        })
        .unwrap();
    let d = ms(t);
    println!(
        "| inspect_pack (ALL checks + whole-file SHA-256, one pass, background) | {:.0} ms | {:.0} MB/s",
        d,
        insp.file_size as f64 / 1e6 / (d / 1000.0)
    );
    println!("   progress marks (ms, %): {:?}", marks.lock().unwrap());
    let t = Instant::now();
    let p = mgr.preview_install_from_inspected(&insp).unwrap();
    println!("| preview_install_from_inspected | {:.1} ms | op={:?}", ms(t), p.operation);
    println!("| => ready to install after | {:.0} ms |", ms(t0));
    cache.store(pack, &fp, &insp).unwrap();
    let t = Instant::now();
    let fp2 = PackFingerprint::of(pack).unwrap();
    let hit = cache.lookup(&fp2).expect("cache hit");
    let p2 = mgr.preview_install_from_inspected(&hit).unwrap();
    println!("| second open: fingerprint + cache hit + preview | {:.1} ms | op={:?}", ms(t), p2.operation);
    let t = Instant::now();
    let flag = std::sync::atomic::AtomicBool::new(false);
    let r = mgr.inspect_pack(pack, &|_, _| {
        if t.elapsed().as_millis() > 300 {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
            false
        } else {
            true
        }
    });
    println!("| cancel at 300 ms -> returned after | {:.0} ms | {:?}", ms(t), r.err().map(|e| e.to_string()));
}

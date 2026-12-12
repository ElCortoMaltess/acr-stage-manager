use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{Result, RsmError};
use crate::pack::hash_file;

static NONCE_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_nonce() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = NONCE_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{ts:x}_{seq}")
}

/// Build a sibling temp path `<dir>/<filename>.rsm_tmp_<nonce>`.
pub fn make_temp_path(target: &Path) -> PathBuf {
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    target.with_file_name(format!("{file_name}.rsm_tmp_{}", next_nonce()))
}

/// Build a sibling backup path `<dir>/<filename>.rsm_bak_<nonce>`.
pub fn make_backup_path(target: &Path) -> PathBuf {
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    target.with_file_name(format!("{file_name}.rsm_bak_{}", next_nonce()))
}

/// Write `data` to a sibling `.rsm_tmp_*` file, fsync, verify SHA-256 on disk, then atomically rename into `target`.
pub fn atomic_write_bytes(target: &Path, data: &[u8]) -> Result<String> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let expected = hex::encode(Sha256::digest(data));
    let tmp = make_temp_path(target);
    {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    let (actual_len, actual_hash) = hash_file(&tmp)?;
    if actual_len != data.len() as u64 || actual_hash != expected {
        let _ = fs::remove_file(&tmp);
        return Err(RsmError::ChecksumMismatch(
            tmp.display().to_string(),
            expected,
            actual_hash,
        ));
    }
    fs::rename(&tmp, target)?;
    Ok(expected)
}

/// Copy `src` to a sibling `.rsm_tmp_*` file next to `target`, fsync, verify SHA-256, then atomically rename into `target`.
pub fn atomic_copy_file(
    src: &Path,
    target: &Path,
    expected_sha256: Option<&str>,
) -> Result<String> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let tmp = make_temp_path(target);
    let copied_hash = copy_to_temp_and_verify(src, &tmp, expected_sha256)?;
    fs::rename(&tmp, target)?;
    Ok(copied_hash)
}

/// Stream-copy `src` to `tmp`, fsync, and verify SHA-256 on disk without renaming yet.
pub fn copy_to_temp_and_verify(
    src: &Path,
    tmp: &Path,
    expected_sha256: Option<&str>,
) -> Result<String> {
    if let Some(parent) = tmp.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut reader = BufReader::new(File::open(src)?);
    let mut writer = File::create(tmp)?;
    let mut src_hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut src_len = 0u64;
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        src_hasher.update(&buf[..n]);
        writer.write_all(&buf[..n])?;
        src_len += n as u64;
    }
    writer.sync_all()?;
    drop(writer);

    let src_hash = hex::encode(src_hasher.finalize());
    let expected = expected_sha256.unwrap_or(&src_hash);

    let (disk_len, disk_hash) = hash_file(tmp)?;
    if disk_len != src_len || !disk_hash.eq_ignore_ascii_case(expected) {
        let _ = fs::remove_file(tmp);
        return Err(RsmError::ChecksumMismatch(
            tmp.display().to_string(),
            expected.to_string(),
            disk_hash,
        ));
    }
    Ok(disk_hash)
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    Install,
    Update,
    Remove,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JournalState {
    Preparing,
    StagingFiles,
    SwappingFiles,
    RebuildingRegistry,
    SwappingRegistry,
    Committed,
    RollingBack,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct TrackedFile {
    pub tmp_path: Option<PathBuf>,
    pub final_path: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub sha256: Option<String>,
    pub existed_before: bool,
}

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct JournalRecord {
    pub tx_id: String,
    pub operation: OperationKind,
    pub stage_id: String,
    pub state: JournalState,
    pub staged_files: Vec<TrackedFile>,
    pub registry_files: Vec<TrackedFile>,
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct RecoveryReport {
    pub had_journal: bool,
    pub rolled_back: bool,
    pub cleaned_committed: bool,
    pub removed_temps: usize,
    pub restored_backups: usize,
    pub removed_partial_finals: usize,
}

/// Crash-safe transaction backed by a persistent `journal.json`.
pub struct Transaction {
    journal_path: PathBuf,
    record: JournalRecord,
}

impl Transaction {
    pub fn begin(
        journal_path: &Path,
        operation: OperationKind,
        stage_id: impl Into<String>,
    ) -> Result<Self> {
        if journal_path.exists() {
            return Err(RsmError::Journal(format!(
                "existing journal found at {}; run recover_journal() before starting a new transaction",
                journal_path.display()
            )));
        }
        let created_at_unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let record = JournalRecord {
            tx_id: format!("tx_{}", next_nonce()),
            operation,
            stage_id: stage_id.into(),
            state: JournalState::Preparing,
            staged_files: Vec::new(),
            registry_files: Vec::new(),
            created_at_unix,
        };
        let tx = Self {
            journal_path: journal_path.to_path_buf(),
            record,
        };
        tx.persist()?;
        Ok(tx)
    }

    pub fn record(&self) -> &JournalRecord {
        &self.record
    }

    fn persist(&self) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.record)?;
        atomic_write_bytes(&self.journal_path, &bytes)?;
        Ok(())
    }

    /// Stage a payload file by copying `src` into a `.rsm_tmp_*` next to `final_path` and verifying SHA-256.
    pub fn stage_file(
        &mut self,
        src: &Path,
        final_path: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<PathBuf> {
        self.record.state = JournalState::StagingFiles;
        let tmp_path = make_temp_path(final_path);
        let existed_before = final_path.exists();
        // Record intent BEFORE copying so even a crash mid-copy knows about `tmp_path`.
        self.record.staged_files.push(TrackedFile {
            tmp_path: Some(tmp_path.clone()),
            final_path: final_path.to_path_buf(),
            backup_path: None,
            sha256: expected_sha256.map(|s| s.to_string()),
            existed_before,
        });
        self.persist()?;

        let sha = copy_to_temp_and_verify(src, &tmp_path, expected_sha256)?;
        if let Some(last) = self.record.staged_files.last_mut() {
            last.sha256 = Some(sha);
        }
        self.persist()?;
        Ok(tmp_path)
    }

    /// Atomically move all staged payload files into their `final_path`s, creating `.rsm_bak_*` backups for pre-existing files.
    pub fn swap_staged_files(&mut self) -> Result<()> {
        self.record.state = JournalState::SwappingFiles;
        self.persist()?;

        for entry in &mut self.record.staged_files {
            if entry.existed_before && entry.final_path.exists() && entry.backup_path.is_none() {
                let bak = make_backup_path(&entry.final_path);
                fs::rename(&entry.final_path, &bak)?;
                entry.backup_path = Some(bak);
            }
            if let Some(tmp) = entry.tmp_path.take() {
                fs::rename(&tmp, &entry.final_path)?;
            }
        }
        self.record.state = JournalState::RebuildingRegistry;
        self.persist()?;
        Ok(())
    }

    /// Stage a rebuilt registry file (`.pak`/`.utoc`/`.ucas`) into a `.rsm_tmp_*` next to `final_path`.
    pub fn stage_registry_file(
        &mut self,
        src: &Path,
        final_path: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<PathBuf> {
        self.record.state = JournalState::RebuildingRegistry;
        let tmp_path = make_temp_path(final_path);
        let existed_before = final_path.exists();
        self.record.registry_files.push(TrackedFile {
            tmp_path: Some(tmp_path.clone()),
            final_path: final_path.to_path_buf(),
            backup_path: None,
            sha256: expected_sha256.map(|s| s.to_string()),
            existed_before,
        });
        self.persist()?;

        let sha = copy_to_temp_and_verify(src, &tmp_path, expected_sha256)?;
        if let Some(last) = self.record.registry_files.last_mut() {
            last.sha256 = Some(sha);
        }
        self.persist()?;
        Ok(tmp_path)
    }

    /// Atomically swap staged registry files into place (backing up previous registry first).
    pub fn swap_registry_files(&mut self) -> Result<()> {
        self.record.state = JournalState::SwappingRegistry;
        self.persist()?;

        for entry in &mut self.record.registry_files {
            if entry.existed_before && entry.final_path.exists() && entry.backup_path.is_none() {
                let bak = make_backup_path(&entry.final_path);
                fs::rename(&entry.final_path, &bak)?;
                entry.backup_path = Some(bak);
            }
            if let Some(tmp) = entry.tmp_path.take() {
                fs::rename(&tmp, &entry.final_path)?;
            }
        }
        self.persist()?;
        Ok(())
    }

    /// Mark transaction committed, delete backup files, and remove `journal.json`.
    pub fn commit(mut self) -> Result<()> {
        self.record.state = JournalState::Committed;
        self.persist()?;

        for entry in self
            .record
            .staged_files
            .iter()
            .chain(self.record.registry_files.iter())
        {
            if let Some(bak) = &entry.backup_path {
                let _ = fs::remove_file(bak);
            }
            if let Some(tmp) = &entry.tmp_path {
                let _ = fs::remove_file(tmp);
            }
        }
        let _ = fs::remove_file(&self.journal_path);
        Ok(())
    }
}

/// Recover from an existing `journal.json` on startup.
/// - If no journal exists: no-op.
/// - If journal is `Committed`: removes any leftover `.rsm_bak_*` / `.rsm_tmp_*` and deletes `journal.json`.
/// - Otherwise: rolls back all uncommitted changes (removes temps, restores backups, removes newly placed finals) and deletes `journal.json`.
pub fn recover_journal(journal_path: &Path) -> Result<RecoveryReport> {
    if !journal_path.exists() {
        return Ok(RecoveryReport {
            had_journal: false,
            rolled_back: false,
            cleaned_committed: false,
            removed_temps: 0,
            restored_backups: 0,
            removed_partial_finals: 0,
        });
    }

    let raw = fs::read(journal_path)?;
    let record: JournalRecord = serde_json::from_slice(&raw)?;

    let mut report = RecoveryReport {
        had_journal: true,
        rolled_back: false,
        cleaned_committed: false,
        removed_temps: 0,
        restored_backups: 0,
        removed_partial_finals: 0,
    };

    if record.state == JournalState::Committed {
        for entry in record
            .staged_files
            .iter()
            .chain(record.registry_files.iter())
        {
            if let Some(bak) = &entry.backup_path {
                if bak.exists() {
                    let _ = fs::remove_file(bak);
                    report.removed_temps += 1;
                }
            }
            if let Some(tmp) = &entry.tmp_path {
                if tmp.exists() {
                    let _ = fs::remove_file(tmp);
                    report.removed_temps += 1;
                }
            }
        }
        let _ = fs::remove_file(journal_path);
        report.cleaned_committed = true;
        return Ok(report);
    }

    // Roll back unfinished operation (registry first, then stage files).
    for entry in record
        .registry_files
        .iter()
        .chain(record.staged_files.iter())
    {
        if let Some(tmp) = &entry.tmp_path {
            if tmp.exists() {
                fs::remove_file(tmp)?;
                report.removed_temps += 1;
            }
        }
        if let Some(bak) = &entry.backup_path {
            if bak.exists() {
                fs::rename(bak, &entry.final_path)?;
                report.restored_backups += 1;
            }
        } else if !entry.existed_before && entry.final_path.exists() {
            fs::remove_file(&entry.final_path)?;
            report.removed_partial_finals += 1;
        }
    }

    let _ = fs::remove_file(journal_path);
    report.rolled_back = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn list_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn atomic_write_and_copy_replace_existing() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("test.pak");
        atomic_write_bytes(&target, b"v1").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"v1");

        atomic_write_bytes(&target, b"v2_longer").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"v2_longer");

        let src = tmp.path().join("src.pak");
        fs::write(&src, b"copied_payload").unwrap();
        let sha = atomic_copy_file(&src, &target, None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"copied_payload");
        assert_eq!(sha.len(), 64);
    }

    #[test]
    fn crash_before_copy_complete_recovers_cleanly() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("~mods");
        fs::create_dir_all(&mods).unwrap();
        let journal = tmp.path().join("journal.json");

        let final_pak = mods.join("zz_rsm_aveyron_es5_P.pak");
        let partial_tmp = make_temp_path(&final_pak);
        fs::write(&partial_tmp, b"HALF_WRITTEN").unwrap();

        // Simulate crash mid-copy: journal recorded tmp_path before copy finished.
        let rec = JournalRecord {
            tx_id: "tx_crash_1".to_string(),
            operation: OperationKind::Install,
            stage_id: "es5".to_string(),
            state: JournalState::StagingFiles,
            staged_files: vec![TrackedFile {
                tmp_path: Some(partial_tmp.clone()),
                final_path: final_pak,
                backup_path: None,
                sha256: None,
                existed_before: false,
            }],
            registry_files: vec![],
            created_at_unix: 1,
        };
        atomic_write_bytes(&journal, &serde_json::to_vec(&rec).unwrap()).unwrap();

        let report = recover_journal(&journal).unwrap();
        assert!(report.had_journal);
        assert!(report.rolled_back);
        assert_eq!(report.removed_temps, 1);
        assert!(!journal.exists());
        assert!(list_files(&mods).is_empty(), "~mods must be completely clean");
    }

    #[test]
    fn crash_after_copy_before_rename_recovers_cleanly() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("~mods");
        fs::create_dir_all(&mods).unwrap();
        let src = tmp.path().join("src.pak");
        fs::write(&src, b"STAGE_PAK_DATA").unwrap();
        let journal = tmp.path().join("journal.json");

        {
            let mut tx = Transaction::begin(&journal, OperationKind::Install, "es5").unwrap();
            tx.stage_file(&src, &mods.join("zz_rsm_aveyron_es5_P.pak"), None)
                .unwrap();
            // Simulate crash: drop tx without calling swap or commit!
        }

        assert!(journal.exists());
        assert_eq!(list_files(&mods).len(), 1); // .rsm_tmp_* sitting in ~mods

        let report = recover_journal(&journal).unwrap();
        assert!(report.rolled_back);
        assert_eq!(report.removed_temps, 1);
        assert!(list_files(&mods).is_empty(), "~mods must have no leftover temps");
    }

    #[test]
    fn crash_before_registry_swap_restores_previous_state() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("~mods");
        fs::create_dir_all(&mods).unwrap();
        let journal = tmp.path().join("journal.json");

        // Pre-existing v1 stage and v1 registry in ~mods
        let stage_pak = mods.join("zz_rsm_aveyron_es5_P.pak");
        let reg_utoc = mods.join("zz_rsm_registry_P.utoc");
        fs::write(&stage_pak, b"OLD_STAGE_V1").unwrap();
        fs::write(&reg_utoc, b"OLD_REGISTRY_V1").unwrap();

        let new_stage_src = tmp.path().join("new_stage.pak");
        let new_reg_src = tmp.path().join("new_reg.utoc");
        fs::write(&new_stage_src, b"NEW_STAGE_V2").unwrap();
        fs::write(&new_reg_src, b"NEW_REGISTRY_V2").unwrap();

        {
            let mut tx = Transaction::begin(&journal, OperationKind::Update, "es5").unwrap();
            tx.stage_file(&new_stage_src, &stage_pak, None).unwrap();
            tx.swap_staged_files().unwrap();
            tx.stage_registry_file(&new_reg_src, &reg_utoc, None)
                .unwrap();
            // Simulate crash right BEFORE swap_registry_files()!
        }

        let report = recover_journal(&journal).unwrap();
        assert!(report.rolled_back);
        assert_eq!(report.removed_temps, 1);
        assert_eq!(report.restored_backups, 1);
        assert_eq!(fs::read(&stage_pak).unwrap(), b"OLD_STAGE_V1");
        assert_eq!(fs::read(&reg_utoc).unwrap(), b"OLD_REGISTRY_V1");
        assert_eq!(
            list_files(&mods),
            vec!["zz_rsm_aveyron_es5_P.pak", "zz_rsm_registry_P.utoc"]
        );
    }

    #[test]
    fn full_transaction_commits_cleanly() {
        let tmp = TempDir::new().unwrap();
        let mods = tmp.path().join("~mods");
        fs::create_dir_all(&mods).unwrap();
        let journal = tmp.path().join("journal.json");

        let stage_src = tmp.path().join("stage.pak");
        let reg_src = tmp.path().join("reg.utoc");
        fs::write(&stage_src, b"STAGE_V1").unwrap();
        fs::write(&reg_src, b"REG_V1").unwrap();

        let stage_dst = mods.join("zz_rsm_aveyron_es5_P.pak");
        let reg_dst = mods.join("zz_rsm_registry_P.utoc");

        let mut tx = Transaction::begin(&journal, OperationKind::Install, "es5").unwrap();
        tx.stage_file(&stage_src, &stage_dst, None).unwrap();
        tx.swap_staged_files().unwrap();
        tx.stage_registry_file(&reg_src, &reg_dst, None).unwrap();
        tx.swap_registry_files().unwrap();
        tx.commit().unwrap();

        assert!(!journal.exists());
        assert_eq!(fs::read(&stage_dst).unwrap(), b"STAGE_V1");
        assert_eq!(fs::read(&reg_dst).unwrap(), b"REG_V1");
        assert_eq!(
            list_files(&mods),
            vec!["zz_rsm_aveyron_es5_P.pak", "zz_rsm_registry_P.utoc"]
        );
    }
}

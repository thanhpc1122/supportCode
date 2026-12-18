use chrono::Local;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;

use crate::config::canonical_key;
use crate::encoding::{
    load_file_preserving, read_file_safely, serialize_preserving_encoding, FileEncodingMeta,
};
use crate::models::{PatchStatus, RestoreItem, TransactionManifest, TxFileEntry};

const MAX_HISTORY_KEEP: usize = 50;
const LOCK_TIMEOUT: Duration = Duration::from_secs(5);
const PERSIST_BACKOFF_MS: [u64; 4] = [30, 60, 120, 250];

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

fn intra_process_locks() -> &'static Mutex<HashSet<PathBuf>> {
    static LOCKS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    LOCKS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct TxLockGuard {
    lock_path: PathBuf,
    file: File,
}

impl Drop for TxLockGuard {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        if let Ok(mut set) = intra_process_locks().lock() {
            set.remove(&self.lock_path);
        }
    }
}

fn acquire_tx_lock(project_root: &Path) -> Result<TxLockGuard, String> {
    let tx_root = tx_backup_root(project_root);
    fs::create_dir_all(&tx_root)
        .map_err(|e| format!("Failed to create transaction directory: {}", e))?;
    let lock_path = dunce::canonicalize(&tx_root)
        .unwrap_or(tx_root)
        .join(".tx.lock");

    let deadline = Instant::now() + LOCK_TIMEOUT;

    // 1. Intra-process exclusion (required because POSIX flock is per open file description)
    loop {
        {
            let mut set = intra_process_locks()
                .lock()
                .map_err(|_| "Transaction lock mutex poisoned.".to_string())?;
            if set.insert(lock_path.clone()) {
                break;
            }
        }
        if Instant::now() >= deadline {
            return Err("Timed out waiting for intra-process transaction lock (5s).".into());
        }
        thread::sleep(Duration::from_millis(15));
    }

    // 2. Inter-process OS file lock (open with read+write+create, never append-only for Win32 LockFileEx)
    let file_res = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path);
    let file = match file_res {
        Ok(f) => f,
        Err(e) => {
            if let Ok(mut set) = intra_process_locks().lock() {
                set.remove(&lock_path);
            }
            return Err(format!("Failed to open .tx.lock: {}", e));
        }
    };

    loop {
        match file.try_lock() {
            Ok(()) => {
                return Ok(TxLockGuard { lock_path, file });
            }
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    if let Ok(mut set) = intra_process_locks().lock() {
                        set.remove(&lock_path);
                    }
                    return Err(
                        "Timed out waiting for exclusive transaction lock (.tx.lock, 5s).".into(),
                    );
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::Error(e)) => {
                if let Ok(mut set) = intra_process_locks().lock() {
                    set.remove(&lock_path);
                }
                return Err(format!("Failed acquiring .tx.lock: {}", e));
            }
        }
    }
}

pub fn compute_text_sha256(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{:02x}", b))
        .collect()
}

pub fn compute_project_fingerprint(project_root: &Path) -> String {
    let key = canonical_key(project_root);
    compute_text_sha256(&key)[..16].to_string()
}

fn is_windows_reserved_segment(seg: &str) -> bool {
    let trimmed = seg.trim_end_matches(['.', ' ']);
    let stem = trimmed.split('.').next().unwrap_or(trimmed);
    WINDOWS_RESERVED_NAMES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(stem))
}

pub fn resolve_safe_subpath(project_root: &Path, rel_path: &str) -> Option<PathBuf> {
    if rel_path.contains('\0') {
        return None;
    }
    let clean = rel_path.trim().replace('\\', "/");
    if clean.is_empty() || clean.starts_with('/') || clean.contains(':') {
        return None;
    }
    let canon_root = dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut joined = canon_root.clone();
    let mut normal_count = 0usize;
    for comp in Path::new(&clean).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_string_lossy();
                if s.is_empty() || s.contains('\0') || is_windows_reserved_segment(&s) {
                    return None;
                }
                joined.push(seg);
                normal_count += 1;
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if normal_count == 0 {
        return None;
    }
    if joined.starts_with(&canon_root) {
        Some(joined)
    } else {
        None
    }
}

fn tx_backup_root(project_root: &Path) -> PathBuf {
    let canon = dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    canon.join("WWtxt").join("Backups").join("Tx")
}

fn next_sequence_number_locked(project_root: &Path) -> u64 {
    let root = tx_backup_root(project_root);
    let _ = fs::create_dir_all(&root);
    let seq_path = root.join("sequence.json");

    let mut current_max = fs::read_to_string(&seq_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("last_sequence")?.as_u64())
        .unwrap_or(0);

    for mf in list_transactions(project_root) {
        if mf.sequence_number > current_max {
            current_max = mf.sequence_number;
        }
    }
    let next = current_max + 1;
    let payload = format!("{{\"last_sequence\": {}}}", next);
    let _ = atomic_write_bytes(&seq_path, payload.as_bytes());
    next
}

pub fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = target
        .parent()
        .ok_or_else(|| "Unable to determine parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed creating directory: {}", e))?;

    #[cfg(unix)]
    let existing_perms = fs::metadata(target).ok().map(|m| m.permissions());

    let mut tmp = NamedTempFile::new_in(parent)
        .map_err(|e| format!("Failed creating temporary file: {}", e))?;
    tmp.write_all(bytes)
        .map_err(|e| format!("Failed writing temporary file: {}", e))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("Failed syncing temporary file: {}", e))?;

    #[cfg(unix)]
    if let Some(perms) = existing_perms {
        let _ = fs::set_permissions(tmp.path(), perms);
    }

    let mut current_tmp = tmp;
    for (attempt, delay_ms) in PERSIST_BACKOFF_MS.iter().enumerate() {
        match current_tmp.persist(target) {
            Ok(_) => return Ok(()),
            Err(pe) => {
                if attempt + 1 >= PERSIST_BACKOFF_MS.len() {
                    return Err(format!("Atomic persist failed: {}", pe.error));
                }
                current_tmp = pe.file;
                thread::sleep(Duration::from_millis(*delay_ms));
            }
        }
    }

    Err("Atomic persist exhausted retries".into())
}

fn atomic_copy_file(src: &Path, target: &Path) -> Result<(), String> {
    let bytes = fs::read(src).map_err(|e| format!("Failed reading snapshot: {}", e))?;
    atomic_write_bytes(target, &bytes)
}

fn cleanup_empty_parents(project_root: &Path, start_dir: Option<&Path>) {
    let canon_root = dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let mut cur = start_dir.map(|p| p.to_path_buf());
    while let Some(dir) = cur {
        if dir == canon_root || !dir.starts_with(&canon_root) {
            break;
        }
        let is_empty = fs::read_dir(&dir)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false);
        if is_empty {
            let _ = fs::remove_dir(&dir);
            cur = dir.parent().map(|p| p.to_path_buf());
        } else {
            break;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitOutcome {
    pub manifest: Option<TransactionManifest>,
    pub committed_count: usize,
    pub errors: Vec<String>,
}

pub fn commit_transaction(
    project_root: &Path,
    items: &mut [RestoreItem],
    note: &str,
) -> CommitOutcome {
    let _lock = match acquire_tx_lock(project_root) {
        Ok(g) => g,
        Err(e) => {
            return CommitOutcome {
                manifest: None,
                committed_count: 0,
                errors: vec![e],
            };
        }
    };

    let mut errors = Vec::new();
    let mut valid_indices: Vec<usize> = Vec::new();
    let mut encoding_metas: HashMap<usize, FileEncodingMeta> = HashMap::new();

    for (idx, item) in items.iter_mut().enumerate() {
        if !item.selected || !item.status.allow_apply() {
            continue;
        }
        let Some(safe_target) = resolve_safe_subpath(project_root, &item.rel_path) else {
            item.status = PatchStatus::Failed;
            errors.push(format!("Unsafe path rejected: {}", item.rel_path));
            continue;
        };
        item.target_path = safe_target;

        let exists_now = item.target_path.is_file();
        if item.is_new_file && exists_now {
            let now_txt = read_file_safely(&item.target_path).unwrap_or_default();
            if compute_text_sha256(&now_txt) != item.source_sha256 {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} was created externally after scan — please rescan.",
                    item.rel_path
                ));
                continue;
            }
            if let Ok(loaded) = load_file_preserving(&item.target_path) {
                encoding_metas.insert(idx, loaded.meta);
            }
        } else if !item.is_new_file {
            if !exists_now {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} was deleted after scan — please rescan.",
                    item.rel_path
                ));
                continue;
            }
            let Ok(loaded) = load_file_preserving(&item.target_path) else {
                item.status = PatchStatus::Failed;
                errors.push(format!("Failed reading {}", item.rel_path));
                continue;
            };
            if compute_text_sha256(&loaded.text_lf) != item.source_sha256 {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} changed on disk since scan (STALE) — please rescan.",
                    item.rel_path
                ));
                continue;
            }
            encoding_metas.insert(idx, loaded.meta);
        } else {
            encoding_metas.insert(idx, FileEncodingMeta::default());
        }
        valid_indices.push(idx);
    }

    if valid_indices.is_empty() {
        return CommitOutcome {
            manifest: None,
            committed_count: 0,
            errors,
        };
    }

    let now = Local::now();
    let seq = next_sequence_number_locked(project_root);
    let tx_id = format!("{}-{:04}", now.format("%Y%m%d-%H%M%S-%3f"), seq);
    let tx_dir = tx_backup_root(project_root).join(&tx_id);
    let before_dir = tx_dir.join("files_before");
    let after_dir = tx_dir.join("files_after");

    if let Err(e) = fs::create_dir_all(&before_dir).and_then(|_| fs::create_dir_all(&after_dir)) {
        errors.push(format!("Failed creating backup directory: {}", e));
        return CommitOutcome {
            manifest: None,
            committed_count: 0,
            errors,
        };
    }

    let mut entries: Vec<TxFileEntry> = Vec::new();
    let mut serialized_payloads: Vec<Vec<u8>> = Vec::with_capacity(valid_indices.len());

    for &idx in &valid_indices {
        let item = &items[idx];
        let existed_before = item.target_path.is_file();
        let mut checksum_before = String::new();

        if existed_before {
            let b_dst = before_dir.join(&item.rel_path);
            if let Some(p) = b_dst.parent() {
                let _ = fs::create_dir_all(p);
            }
            if let Err(e) = fs::copy(&item.target_path, &b_dst) {
                let _ = fs::remove_dir_all(&tx_dir);
                errors.push(format!("Failed backing up {}: {}", item.rel_path, e));
                return CommitOutcome {
                    manifest: None,
                    committed_count: 0,
                    errors,
                };
            }
            checksum_before = item.source_sha256.clone();
        }

        let meta = encoding_metas
            .get(&idx)
            .copied()
            .unwrap_or_default();
        let final_bytes = serialize_preserving_encoding(&item.final_content, &meta);

        let a_dst = after_dir.join(&item.rel_path);
        if let Some(p) = a_dst.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Err(e) = fs::write(&a_dst, &final_bytes) {
            let _ = fs::remove_dir_all(&tx_dir);
            errors.push(format!("Failed saving after-snapshot {}: {}", item.rel_path, e));
            return CommitOutcome {
                manifest: None,
                committed_count: 0,
                errors,
            };
        }

        serialized_payloads.push(final_bytes);
        entries.push(TxFileEntry {
            rel_path: item.rel_path.clone(),
            existed_before,
            operation: if item.is_patch {
                "PATCH".into()
            } else {
                "FULL".into()
            },
            checksum_before,
            checksum_after: compute_text_sha256(&item.final_content),
        });
    }

    let mut written: Vec<usize> = Vec::new();
    let mut commit_err: Option<String> = None;

    for (pos, &idx) in valid_indices.iter().enumerate() {
        let item = &items[idx];
        if let Err(e) = atomic_write_bytes(&item.target_path, &serialized_payloads[pos]) {
            commit_err = Some(format!("Failed writing {}: {}", item.rel_path, e));
            break;
        }
        written.push(pos);
    }

    if let Some(err_msg) = commit_err {
        for pos in written.into_iter().rev() {
            let fe = &entries[pos];
            if let Some(t_abs) = resolve_safe_subpath(project_root, &fe.rel_path) {
                if fe.existed_before {
                    let b_src = before_dir.join(&fe.rel_path);
                    let _ = atomic_copy_file(&b_src, &t_abs);
                } else {
                    let _ = fs::remove_file(&t_abs);
                    cleanup_empty_parents(project_root, t_abs.parent());
                }
            }
        }
        let _ = fs::remove_dir_all(&tx_dir);
        errors.push(err_msg);
        return CommitOutcome {
            manifest: None,
            committed_count: 0,
            errors,
        };
    }

    let new_cnt = entries.iter().filter(|e| !e.existed_before).count();
    let mod_cnt = entries.len() - new_cnt;
    let summary = match (mod_cnt, new_cnt) {
        (m, 0) => format!("{} modified", m),
        (0, n) => format!("{} created", n),
        (m, n) => format!("{} modified, {} created", m, n),
    };

    let canon_root = dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let manifest = TransactionManifest {
        transaction_id: tx_id,
        sequence_number: seq,
        timestamp: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        project_root: canon_root.to_string_lossy().to_string(),
        project_fingerprint: compute_project_fingerprint(&canon_root),
        summary,
        note: note.trim().to_string(),
        files: entries,
    };

    if let Ok(json) = serde_json::to_string_pretty(&manifest) {
        let _ = atomic_write_bytes(&tx_dir.join("manifest.json"), json.as_bytes());
    }
    prune_old_transactions(project_root);

    CommitOutcome {
        committed_count: valid_indices.len(),
        manifest: Some(manifest),
        errors,
    }
}

pub fn list_transactions(project_root: &Path) -> Vec<TransactionManifest> {
    let root = tx_backup_root(project_root);
    let Ok(rd) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let expected_fp = compute_project_fingerprint(project_root);
    let mut list = Vec::new();

    for entry in rd.flatten() {
        if !entry.path().is_dir() {
            continue;
        }
        let mf_path = entry.path().join("manifest.json");
        if let Ok(raw) = fs::read_to_string(&mf_path) {
            if let Ok(mf) = serde_json::from_str::<TransactionManifest>(&raw) {
                if mf.project_fingerprint == expected_fp {
                    list.push(mf);
                }
            }
        }
    }

    list.sort_by(|a, b| {
        b.sequence_number
            .cmp(&a.sequence_number)
            .then_with(|| b.transaction_id.cmp(&a.transaction_id))
    });
    list
}

pub fn resolve_transaction_id(project_root: &Path, selector: &str) -> Option<String> {
    let trimmed = selector.trim().trim_start_matches('#');
    let all = list_transactions(project_root);
    if let Some(exact) = all.iter().find(|m| m.transaction_id == trimmed) {
        return Some(exact.transaction_id.clone());
    }
    if let Ok(seq) = trimmed.parse::<u64>() {
        if let Some(by_seq) = all.iter().find(|m| m.sequence_number == seq) {
            return Some(by_seq.transaction_id.clone());
        }
    }
    None
}

pub fn find_externally_modified_since_latest(project_root: &Path) -> Vec<String> {
    let all = list_transactions(project_root);
    let Some(latest) = all.first() else {
        return Vec::new();
    };
    let mut modified = Vec::new();
    for fe in &latest.files {
        if let Some(abs) = resolve_safe_subpath(project_root, &fe.rel_path) {
            if abs.is_file() {
                let disk_txt = read_file_safely(&abs).unwrap_or_default();
                if compute_text_sha256(&disk_txt) != fe.checksum_after {
                    modified.push(fe.rel_path.clone());
                }
            } else {
                modified.push(fe.rel_path.clone());
            }
        }
    }
    modified.sort();
    modified
}

fn prune_old_transactions(project_root: &Path) {
    let all = list_transactions(project_root);
    if all.len() <= MAX_HISTORY_KEEP {
        return;
    }
    let root = tx_backup_root(project_root);
    for old in &all[MAX_HISTORY_KEEP..] {
        let _ = fs::remove_dir_all(root.join(&old.transaction_id));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RewindImpact {
    pub affected_milestones: usize,
    pub files_to_restore: Vec<String>,
    pub files_to_delete: Vec<String>,
    pub externally_modified: Vec<String>,
}

pub fn inspect_rewind_impact(
    project_root: &Path,
    target_tx_id: &str,
    before_target: bool,
) -> Result<RewindImpact, String> {
    let all = list_transactions(project_root);
    let Some(target_pos) = all.iter().position(|m| m.transaction_id == target_tx_id) else {
        return Err("Target transaction milestone not found.".into());
    };

    let mut to_restore: BTreeSet<String> = BTreeSet::new();
    let mut to_delete: BTreeSet<String> = BTreeSet::new();
    let mut latest_checksum_by_file: HashMap<String, String> = HashMap::new();

    let undo_slice = if before_target {
        &all[..=target_pos]
    } else {
        &all[..target_pos]
    };

    for mf in undo_slice {
        for fe in &mf.files {
            latest_checksum_by_file
                .entry(fe.rel_path.clone())
                .or_insert_with(|| fe.checksum_after.clone());
            if fe.existed_before {
                to_restore.insert(fe.rel_path.clone());
            } else {
                to_delete.insert(fe.rel_path.clone());
            }
        }
    }

    if !before_target {
        for fe in &all[target_pos].files {
            latest_checksum_by_file
                .entry(fe.rel_path.clone())
                .or_insert_with(|| fe.checksum_after.clone());
            to_restore.insert(fe.rel_path.clone());
            to_delete.remove(&fe.rel_path);
        }
    }

    let mut externally_modified = Vec::new();
    for (rel, expected_sha) in &latest_checksum_by_file {
        if let Some(abs) = resolve_safe_subpath(project_root, rel) {
            if abs.is_file() {
                let disk_txt = read_file_safely(&abs).unwrap_or_default();
                if compute_text_sha256(&disk_txt) != *expected_sha {
                    externally_modified.push(rel.clone());
                }
            }
        }
    }
    externally_modified.sort();

    Ok(RewindImpact {
        affected_milestones: undo_slice.len(),
        files_to_restore: to_restore.into_iter().collect(),
        files_to_delete: to_delete.into_iter().collect(),
        externally_modified,
    })
}

pub fn create_safety_backup_snapshot(
    project_root: &Path,
    rel_paths: &[String],
) -> Result<String, String> {
    if rel_paths.is_empty() {
        return Ok(String::new());
    }
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let canon = dunce::canonicalize(project_root).unwrap_or_else(|_| project_root.to_path_buf());
    let snap_dir = canon
        .join("WWtxt")
        .join("Backups")
        .join("SafetySnapshots")
        .join(&stamp);
    fs::create_dir_all(&snap_dir)
        .map_err(|e| format!("Failed creating SafetySnapshot directory: {}", e))?;

    for rel in rel_paths {
        if let Some(src) = resolve_safe_subpath(project_root, rel) {
            if src.is_file() {
                let dst = snap_dir.join(rel);
                if let Some(p) = dst.parent() {
                    let _ = fs::create_dir_all(p);
                }
                fs::copy(&src, &dst)
                    .map_err(|e| format!("Failed creating safety backup for {}: {}", rel, e))?;
            }
        }
    }
    Ok(format!("WWtxt/Backups/SafetySnapshots/{}", stamp))
}

fn undo_single_transaction_inner(
    project_root: &Path,
    tx_id: &str,
) -> Result<(usize, usize), String> {
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| format!("Manifest not found for transaction {}", tx_id))?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Corrupt manifest: {}", e))?;

    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Transaction does not belong to current project.".into());
    }

    let before_dir = tx_dir.join("files_before");
    let mut restored = 0usize;
    let mut deleted = 0usize;

    for fe in &mf.files {
        let Some(target_abs) = resolve_safe_subpath(project_root, &fe.rel_path) else {
            continue;
        };
        if fe.existed_before {
            let b_src = before_dir.join(&fe.rel_path);
            if !b_src.is_file() {
                return Err(format!("Missing backup snapshot for {}", fe.rel_path));
            }
            atomic_copy_file(&b_src, &target_abs)?;
            restored += 1;
        } else {
            if target_abs.is_file() {
                fs::remove_file(&target_abs)
                    .map_err(|e| format!("Failed deleting created file {}: {}", fe.rel_path, e))?;
                cleanup_empty_parents(project_root, target_abs.parent());
            }
            deleted += 1;
        }
    }

    let _ = fs::remove_dir_all(&tx_dir);
    Ok((restored, deleted))
}

pub fn undo_single_transaction(
    project_root: &Path,
    tx_id: &str,
) -> Result<(usize, usize), String> {
    let _lock = acquire_tx_lock(project_root)?;
    undo_single_transaction_inner(project_root, tx_id)
}

pub fn rewind_to_transaction(
    project_root: &Path,
    target_tx_id: &str,
    before_target: bool,
) -> Result<(usize, usize, usize), String> {
    let _lock = acquire_tx_lock(project_root)?;
    let all = list_transactions(project_root);
    let Some(target_pos) = all.iter().position(|m| m.transaction_id == target_tx_id) else {
        return Err("Target transaction milestone not found.".into());
    };

    let target_mf = all[target_pos].clone();
    let newer = &all[..target_pos];
    let mut total_restored = 0usize;
    let mut total_deleted = 0usize;

    for mf in newer {
        let (r, d) = undo_single_transaction_inner(project_root, &mf.transaction_id)?;
        total_restored += r;
        total_deleted += d;
    }

    if before_target {
        let (r, d) = undo_single_transaction_inner(project_root, &target_mf.transaction_id)?;
        total_restored += r;
        total_deleted += d;
        return Ok((newer.len() + 1, total_restored, total_deleted));
    }

    let after_dir = tx_backup_root(project_root)
        .join(&target_mf.transaction_id)
        .join("files_after");
    for fe in &target_mf.files {
        let Some(target_abs) = resolve_safe_subpath(project_root, &fe.rel_path) else {
            continue;
        };
        let a_src = after_dir.join(&fe.rel_path);
        if a_src.is_file() {
            atomic_copy_file(&a_src, &target_abs)?;
            total_restored += 1;
        }
    }

    Ok((newer.len(), total_restored, total_deleted))
}

fn is_safe_tx_id(tx_id: &str) -> bool {
    !tx_id.is_empty() && !tx_id.contains('/') && !tx_id.contains('\\') && !tx_id.contains("..")
}

pub fn read_transaction_file_snapshots(
    project_root: &Path,
    tx_id: &str,
    rel_path: &str,
) -> Result<(String, String), String> {
    if !is_safe_tx_id(tx_id) || resolve_safe_subpath(project_root, rel_path).is_none() {
        return Err("Invalid transaction ID or path.".into());
    }
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| "Transaction manifest not found.".to_string())?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Corrupt manifest: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Transaction does not belong to current project.".into());
    }

    let before_path = tx_dir.join("files_before").join(rel_path);
    let after_path = tx_dir.join("files_after").join(rel_path);

    let before = if before_path.is_file() {
        read_file_safely(&before_path).unwrap_or_default()
    } else {
        String::new()
    };
    let after = if after_path.is_file() {
        read_file_safely(&after_path).unwrap_or_default()
    } else {
        String::new()
    };
    Ok((before, after))
}

pub fn read_transaction_file_vs_disk(
    project_root: &Path,
    tx_id: &str,
    rel_path: &str,
) -> Result<(String, String), String> {
    let (_, after) = read_transaction_file_snapshots(project_root, tx_id, rel_path)?;
    let Some(abs) = resolve_safe_subpath(project_root, rel_path) else {
        return Err("Invalid path.".into());
    };
    let disk = if abs.is_file() {
        read_file_safely(&abs).unwrap_or_default()
    } else {
        String::new()
    };
    Ok((after, disk))
}

pub fn update_transaction_note(
    project_root: &Path,
    tx_id: &str,
    new_note: &str,
) -> Result<(), String> {
    if !is_safe_tx_id(tx_id) {
        return Err("Invalid transaction ID.".into());
    }
    let _lock = acquire_tx_lock(project_root)?;
    let mf_path = tx_backup_root(project_root).join(tx_id).join("manifest.json");
    let raw = fs::read_to_string(&mf_path)
        .map_err(|_| format!("Manifest not found for transaction {}", tx_id))?;
    let mut mf: TransactionManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Corrupt manifest: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Transaction does not belong to current project.".into());
    }
    mf.note = new_note.trim().to_string();
    let json =
        serde_json::to_string_pretty(&mf).map_err(|e| format!("Serialization error: {}", e))?;
    atomic_write_bytes(&mf_path, json.as_bytes())
}

pub fn restore_single_file_from_tx(
    project_root: &Path,
    tx_id: &str,
    rel_path: &str,
    before_change: bool,
) -> Result<String, String> {
    if !is_safe_tx_id(tx_id) {
        return Err("Invalid transaction ID.".into());
    }
    let _lock = acquire_tx_lock(project_root)?;
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| format!("Manifest not found for transaction {}", tx_id))?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Corrupt manifest: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Transaction does not belong to current project.".into());
    }

    let Some(fe) = mf.files.iter().find(|f| f.rel_path == rel_path) else {
        return Err(format!(
            "File {} not found in milestone #{}.",
            rel_path, mf.sequence_number
        ));
    };
    let Some(target_abs) = resolve_safe_subpath(project_root, &fe.rel_path) else {
        return Err(format!("Unsafe path: {}", fe.rel_path));
    };

    if before_change {
        if fe.existed_before {
            let src = tx_dir.join("files_before").join(&fe.rel_path);
            if !src.is_file() {
                return Err(format!("Missing before-snapshot for {}", fe.rel_path));
            }
            atomic_copy_file(&src, &target_abs)?;
            Ok(format!(
                "Restored {} to state BEFORE Milestone #{}.",
                fe.rel_path, mf.sequence_number
            ))
        } else {
            if target_abs.is_file() {
                fs::remove_file(&target_abs)
                    .map_err(|e| format!("Failed deleting {}: {}", fe.rel_path, e))?;
                cleanup_empty_parents(project_root, target_abs.parent());
            }
            Ok(format!(
                "Removed newly created file {} (BEFORE Milestone #{}).",
                fe.rel_path, mf.sequence_number
            ))
        }
    } else {
        let src = tx_dir.join("files_after").join(&fe.rel_path);
        if !src.is_file() {
            return Err(format!("Missing after-snapshot for {}", fe.rel_path));
        }
        atomic_copy_file(&src, &target_abs)?;
        Ok(format!(
            "Restored {} to state AFTER Milestone #{}.",
            fe.rel_path, mf.sequence_number
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::healer::{MARKER_REPLACE, MARKER_SEARCH, TAG_END, TAG_PATCH, TAG_START};
    use crate::patch_engine::scan_payload_against_project;
    use std::process::Command;
    use tempfile::tempdir;

    #[test]
    fn test_resolve_safe_subpath_blocks_traversal_and_reserved_windows_names() {
        let dir = tempdir().unwrap();
        assert!(resolve_safe_subpath(dir.path(), "../secret.txt").is_none());
        assert!(resolve_safe_subpath(dir.path(), "src/CON.txt").is_none());
        assert!(resolve_safe_subpath(dir.path(), "COM1").is_none());
        assert!(resolve_safe_subpath(dir.path(), "a\0b.rs").is_none());
        assert!(resolve_safe_subpath(dir.path(), "src/main.rs").is_some());
    }

    #[test]
    fn test_commit_and_rewind_to_nth() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        let demo = tmp.join("hello.txt");
        fs::write(&demo, "v0\n").unwrap();

        let p1 = format!("{} hello.txt@@\nv1\n{} hello.txt@@\n", TAG_START, TAG_END);
        let (mut items1, _, _) = scan_payload_against_project(tmp, &p1);
        let c1 = commit_transaction(tmp, &mut items1, "lan 1");
        assert_eq!(c1.committed_count, 1);
        let tx1_id = c1.manifest.unwrap().transaction_id;

        update_transaction_note(tmp, &tx1_id, "ghi chu moi").unwrap();
        let (before, after) = read_transaction_file_snapshots(tmp, &tx1_id, "hello.txt").unwrap();
        assert_eq!(before, "v0\n");
        assert_eq!(after, "v1\n");

        let p2 = format!("{} hello.txt@@\nv2\n{} hello.txt@@\n", TAG_START, TAG_END);
        let (mut items2, _, _) = scan_payload_against_project(tmp, &p2);
        let c2 = commit_transaction(tmp, &mut items2, "lan 2");
        assert_eq!(c2.committed_count, 1);
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v2\n");

        restore_single_file_from_tx(tmp, &tx1_id, "hello.txt", false).unwrap();
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v1\n");

        let (undone, _, _) = rewind_to_transaction(tmp, &tx1_id, false).unwrap();
        assert_eq!(undone, 1);
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v1\n");
    }

    #[test]
    fn test_pre_rewind_external_disk_change_detection() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        let demo = tmp.join("app.ts");
        fs::write(&demo, "v0\n").unwrap();

        let p1 = format!("{} app.ts@@\nv1\n{} app.ts@@\n", TAG_START, TAG_END);
        let (mut items1, _, _) = scan_payload_against_project(tmp, &p1);
        let c1 = commit_transaction(tmp, &mut items1, "lan 1");
        let tx1_id = c1.manifest.unwrap().transaction_id;

        fs::write(&demo, "v1_manual_edit\n").unwrap();

        let impact = inspect_rewind_impact(tmp, &tx1_id, true).unwrap();
        assert_eq!(impact.affected_milestones, 1);
        assert_eq!(impact.externally_modified, vec!["app.ts".to_string()]);

        let (ms_after, disk_now) = read_transaction_file_vs_disk(tmp, &tx1_id, "app.ts").unwrap();
        assert_eq!(ms_after, "v1\n");
        assert_eq!(disk_now, "v1_manual_edit\n");
    }

    #[test]
    fn test_commit_preserves_crlf_and_utf8_bom() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        let file = tmp.join("win.ts");
        let mut raw = vec![0xEF, 0xBB, 0xBF];
        raw.extend_from_slice(b"const a = 1;\r\nconst b = 2;\r\n");
        fs::write(&file, &raw).unwrap();

        let sep = concat!("==", "==");
        let payload = format!(
            "{tp} win.ts@@\n{ms}\nconst a = 1;\n{sep}\nconst a = 42;\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        );
        let (mut items, _, _) = scan_payload_against_project(tmp, &payload);
        let outcome = commit_transaction(tmp, &mut items, "preserve crlf bom");
        assert_eq!(outcome.committed_count, 1);

        let on_disk = fs::read(&file).unwrap();
        assert!(on_disk.starts_with(&[0xEF, 0xBB, 0xBF]));
        assert_eq!(&on_disk[3..], b"const a = 42;\r\nconst b = 2;\r\n");
    }

    #[cfg(unix)]
    #[test]
    fn test_commit_preserves_unix_executable_bit() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().unwrap();
        let tmp = dir.path();
        let script = tmp.join("run.sh");
        fs::write(&script, "#!/bin/sh\necho old\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        let sep = concat!("==", "==");
        let payload = format!(
            "{tp} run.sh@@\n{ms}\necho old\n{sep}\necho new\n{mr}\n",
            tp = TAG_PATCH,
            ms = MARKER_SEARCH,
            sep = sep,
            mr = MARKER_REPLACE
        );
        let (mut items, _, _) = scan_payload_against_project(tmp, &payload);
        let outcome = commit_transaction(tmp, &mut items, "keep +x");
        assert_eq!(outcome.committed_count, 1);

        let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn test_multiprocess_concurrent_transaction_locking() {
        if let Ok(target_dir) = std::env::var("SMARTPATCH_MP_LOCK_TEST_DIR") {
            let root = PathBuf::from(target_dir);
            let worker = std::env::var("SMARTPATCH_MP_WORKER_ID").unwrap_or_else(|_| "0".into());
            for i in 0..3 {
                let rel = format!("worker_{}_{}.txt", worker, i);
                let p = format!("{ts} {rel}@@\nval={worker}-{i}\n{te} {rel}@@\n", ts = TAG_START, te = TAG_END);
                let (mut items, _, _) = scan_payload_against_project(&root, &p);
                let res = commit_transaction(&root, &mut items, &format!("w{}-{}", worker, i));
                assert_eq!(res.committed_count, 1, "errors: {:?}", res.errors);
            }
            return;
        }

        let dir = tempdir().unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut child1 = Command::new(&exe)
            .args(["--exact", "history::tests::test_multiprocess_concurrent_transaction_locking", "--nocapture"])
            .env("SMARTPATCH_MP_LOCK_TEST_DIR", dir.path())
            .env("SMARTPATCH_MP_WORKER_ID", "1")
            .spawn()
            .unwrap();
        let mut child2 = Command::new(&exe)
            .args(["--exact", "history::tests::test_multiprocess_concurrent_transaction_locking", "--nocapture"])
            .env("SMARTPATCH_MP_LOCK_TEST_DIR", dir.path())
            .env("SMARTPATCH_MP_WORKER_ID", "2")
            .spawn()
            .unwrap();

        assert!(child1.wait().unwrap().success());
        assert!(child2.wait().unwrap().success());

        let txs = list_transactions(dir.path());
        assert_eq!(txs.len(), 6);
        let mut seqs: Vec<u64> = txs.iter().map(|t| t.sequence_number).collect();
        seqs.sort_unstable();
        assert_eq!(seqs, vec![1, 2, 3, 4, 5, 6]);
    }
}

use chrono::Local;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::healer::read_file_safely;
use super::models::{PatchStatus, RestoreItem, TransactionManifest, TxFileEntry};

const MAX_HISTORY_KEEP: usize = 50;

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
    let norm = project_root.to_string_lossy().replace('\\', "/");
    let key = if cfg!(windows) {
        norm.to_lowercase()
    } else {
        norm
    };
    compute_text_sha256(&key)[..16].to_string()
}

pub fn resolve_safe_subpath(project_root: &Path, rel_path: &str) -> Option<PathBuf> {
    let clean = rel_path.trim().replace('\\', "/");
    if clean.is_empty() || clean.starts_with('/') || clean.contains(':') {
        return None;
    }
    let mut joined = project_root.to_path_buf();
    for comp in Path::new(&clean).components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if joined.starts_with(project_root) {
        Some(joined)
    } else {
        None
    }
}

fn tx_backup_root(project_root: &Path) -> PathBuf {
    project_root.join("WWtxt").join("Backups").join("Tx")
}

fn next_sequence_number(project_root: &Path) -> u64 {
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
    let _ = fs::write(&seq_path, format!("{{\"last_sequence\": {}}}", next));
    next
}

fn atomic_write_file(target: &Path, content: &str) -> Result<(), String> {
    let parent = target.parent().ok_or("Không xác định được thư mục cha")?;
    fs::create_dir_all(parent).map_err(|e| format!("Lỗi tạo thư mục: {}", e))?;
    let fname = target
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let tmp = parent.join(format!(".{}.ww_tmp", fname));
    fs::write(&tmp, content.as_bytes()).map_err(|e| format!("Lỗi ghi file tạm: {}", e))?;

    let mut last_err = String::new();
    for attempt in 0..3 {
        match fs::rename(&tmp, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(format!("Lỗi đổi tên nguyên tử: {}", last_err))
}

fn cleanup_empty_parents(project_root: &Path, start_dir: Option<&Path>) {
    let mut cur = start_dir.map(|p| p.to_path_buf());
    while let Some(dir) = cur {
        if dir == project_root || !dir.starts_with(project_root) {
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
    let mut errors = Vec::new();
    let mut valid_indices = Vec::new();

    for (idx, item) in items.iter_mut().enumerate() {
        if !item.selected || !item.status.allow_apply() {
            continue;
        }
        if resolve_safe_subpath(project_root, &item.rel_path).is_none() {
            item.status = PatchStatus::Failed;
            errors.push(format!("Đường dẫn không hợp lệ: {}", item.rel_path));
            continue;
        }
        let exists_now = item.target_path.is_file();
        if item.is_new_file && exists_now {
            let now_txt = read_file_safely(&item.target_path).unwrap_or_default();
            if compute_text_sha256(&now_txt) != item.source_sha256 {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} vừa được tạo ngoài IDE sau khi quét — hãy dán/quét lại.",
                    item.rel_path
                ));
                continue;
            }
        } else if !item.is_new_file {
            if !exists_now {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} đã bị xóa sau khi quét — hãy dán/quét lại.",
                    item.rel_path
                ));
                continue;
            }
            let now_txt = read_file_safely(&item.target_path).unwrap_or_default();
            if compute_text_sha256(&now_txt) != item.source_sha256 {
                item.status = PatchStatus::StaleSource;
                item.selected = false;
                errors.push(format!(
                    "File {} đã thay đổi trên đĩa sau khi quét (STALE) — hãy quét lại.",
                    item.rel_path
                ));
                continue;
            }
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
    let seq = next_sequence_number(project_root);
    let tx_id = format!("{}-{:04}", now.format("%Y%m%d-%H%M%S-%3f"), seq);
    let tx_dir = tx_backup_root(project_root).join(&tx_id);
    let before_dir = tx_dir.join("files_before");
    let after_dir = tx_dir.join("files_after");

    if let Err(e) = fs::create_dir_all(&before_dir).and_then(|_| fs::create_dir_all(&after_dir)) {
        errors.push(format!("Không thể tạo thư mục backup: {}", e));
        return CommitOutcome {
            manifest: None,
            committed_count: 0,
            errors,
        };
    }

    let mut entries: Vec<TxFileEntry> = Vec::new();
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
                errors.push(format!("Lỗi sao lưu {}: {}", item.rel_path, e));
                return CommitOutcome {
                    manifest: None,
                    committed_count: 0,
                    errors,
                };
            }
            checksum_before = item.source_sha256.clone();
        }

        let a_dst = after_dir.join(&item.rel_path);
        if let Some(p) = a_dst.parent() {
            let _ = fs::create_dir_all(p);
        }
        if let Err(e) = fs::write(&a_dst, item.final_content.as_bytes()) {
            let _ = fs::remove_dir_all(&tx_dir);
            errors.push(format!("Lỗi lưu snapshot sau vá {}: {}", item.rel_path, e));
            return CommitOutcome {
                manifest: None,
                committed_count: 0,
                errors,
            };
        }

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
        if let Err(e) = atomic_write_file(&item.target_path, &item.final_content) {
            commit_err = Some(format!("Lỗi ghi {}: {}", item.rel_path, e));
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
                    let _ = fs::copy(&b_src, &t_abs);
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
        (m, 0) => format!("{} sửa", m),
        (0, n) => format!("{} tạo mới", n),
        (m, n) => format!("{} sửa, {} tạo mới", m, n),
    };

    let manifest = TransactionManifest {
        transaction_id: tx_id,
        sequence_number: seq,
        timestamp: now.format("%Y-%m-%d %H:%M:%S").to_string(),
        project_root: project_root.to_string_lossy().to_string(),
        project_fingerprint: compute_project_fingerprint(project_root),
        summary,
        note: note.trim().to_string(),
        files: entries,
    };

    if let Ok(json) = serde_json::to_string_pretty(&manifest) {
        let _ = fs::write(tx_dir.join("manifest.json"), json);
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

#[derive(Debug, Clone, Default)]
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
        return Err("Không tìm thấy mốc giao dịch đã chọn.".into());
    };

    let mut to_restore: BTreeSet<String> = BTreeSet::new();
    let mut to_delete: BTreeSet<String> = BTreeSet::new();
    let mut latest_checksum_by_file: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();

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
    let snap_dir = project_root
        .join("WWtxt")
        .join("Backups")
        .join("SafetySnapshots")
        .join(&stamp);
    fs::create_dir_all(&snap_dir).map_err(|e| format!("Lỗi tạo thư mục SafetySnapshot: {}", e))?;

    for rel in rel_paths {
        if let Some(src) = resolve_safe_subpath(project_root, rel) {
            if src.is_file() {
                let dst = snap_dir.join(rel);
                if let Some(p) = dst.parent() {
                    let _ = fs::create_dir_all(p);
                }
                fs::copy(&src, &dst).map_err(|e| format!("Lỗi sao lưu an toàn {}: {}", rel, e))?;
            }
        }
    }
    Ok(format!("WWtxt/Backups/SafetySnapshots/{}", stamp))
}

pub fn undo_single_transaction(
    project_root: &Path,
    tx_id: &str,
) -> Result<(usize, usize), String> {
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| format!("Không tìm thấy manifest cho giao dịch {}", tx_id))?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Manifest bị lỗi: {}", e))?;

    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Giao dịch không thuộc dự án hiện tại.".into());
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
                return Err(format!("Thiếu file backup cho {}", fe.rel_path));
            }
            if let Some(p) = target_abs.parent() {
                let _ = fs::create_dir_all(p);
            }
            fs::copy(&b_src, &target_abs)
                .map_err(|e| format!("Lỗi khôi phục {}: {}", fe.rel_path, e))?;
            restored += 1;
        } else {
            if target_abs.is_file() {
                fs::remove_file(&target_abs)
                    .map_err(|e| format!("Lỗi xóa file phát sinh {}: {}", fe.rel_path, e))?;
                cleanup_empty_parents(project_root, target_abs.parent());
            }
            deleted += 1;
        }
    }

    let _ = fs::remove_dir_all(&tx_dir);
    Ok((restored, deleted))
}

pub fn rewind_to_transaction(
    project_root: &Path,
    target_tx_id: &str,
    before_target: bool,
) -> Result<(usize, usize, usize), String> {
    let all = list_transactions(project_root);
    let Some(target_pos) = all.iter().position(|m| m.transaction_id == target_tx_id) else {
        return Err("Không tìm thấy mốc giao dịch đã chọn.".into());
    };

    let target_mf = all[target_pos].clone();
    let newer = &all[..target_pos];
    let mut total_restored = 0usize;
    let mut total_deleted = 0usize;

    for mf in newer {
        let (r, d) = undo_single_transaction(project_root, &mf.transaction_id)?;
        total_restored += r;
        total_deleted += d;
    }

    if before_target {
        let (r, d) = undo_single_transaction(project_root, &target_mf.transaction_id)?;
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
            if let Some(p) = target_abs.parent() {
                let _ = fs::create_dir_all(p);
            }
            fs::copy(&a_src, &target_abs).map_err(|e| {
                format!("Lỗi đồng bộ file mốc #{}: {}", target_mf.sequence_number, e)
            })?;
            total_restored += 1;
        }
    }

    Ok((newer.len(), total_restored, total_deleted))
}

fn is_safe_tx_id(tx_id: &str) -> bool {
    !tx_id.is_empty() && !tx_id.contains('/') && !tx_id.contains('\\') && !tx_id.contains("..")
}

fn atomic_copy_file(src: &Path, target: &Path) -> Result<(), String> {
    let bytes = fs::read(src).map_err(|e| format!("Lỗi đọc snapshot: {}", e))?;
    let parent = target.parent().ok_or("Không xác định được thư mục cha")?;
    fs::create_dir_all(parent).map_err(|e| format!("Lỗi tạo thư mục: {}", e))?;
    let fname = target
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let tmp = parent.join(format!(".{}.ww_tmp", fname));
    fs::write(&tmp, &bytes).map_err(|e| format!("Lỗi ghi file tạm: {}", e))?;

    let mut last_err = String::new();
    for attempt in 0..3 {
        match fs::rename(&tmp, target) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(40));
                }
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(format!("Lỗi đổi tên nguyên tử: {}", last_err))
}

pub fn read_transaction_file_snapshots(
    project_root: &Path,
    tx_id: &str,
    rel_path: &str,
) -> Result<(String, String), String> {
    if !is_safe_tx_id(tx_id) || resolve_safe_subpath(project_root, rel_path).is_none() {
        return Err("Đường dẫn hoặc mã giao dịch không hợp lệ.".into());
    }
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| "Không tìm thấy manifest giao dịch.".to_string())?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Manifest bị lỗi: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Giao dịch không thuộc dự án hiện tại.".into());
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
        return Err("Đường dẫn không hợp lệ.".into());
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
        return Err("Mã giao dịch không hợp lệ.".into());
    }
    let mf_path = tx_backup_root(project_root).join(tx_id).join("manifest.json");
    let raw = fs::read_to_string(&mf_path)
        .map_err(|_| format!("Không tìm thấy manifest cho giao dịch {}", tx_id))?;
    let mut mf: TransactionManifest =
        serde_json::from_str(&raw).map_err(|e| format!("Manifest bị lỗi: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Giao dịch không thuộc dự án hiện tại.".into());
    }
    mf.note = new_note.trim().to_string();
    let json =
        serde_json::to_string_pretty(&mf).map_err(|e| format!("Lỗi tuần tự hóa JSON: {}", e))?;
    atomic_write_file(&mf_path, &json)
}

pub fn restore_single_file_from_tx(
    project_root: &Path,
    tx_id: &str,
    rel_path: &str,
    before_change: bool,
) -> Result<String, String> {
    if !is_safe_tx_id(tx_id) {
        return Err("Mã giao dịch không hợp lệ.".into());
    }
    let tx_dir = tx_backup_root(project_root).join(tx_id);
    let mf_raw = fs::read_to_string(tx_dir.join("manifest.json"))
        .map_err(|_| format!("Không tìm thấy manifest cho giao dịch {}", tx_id))?;
    let mf: TransactionManifest =
        serde_json::from_str(&mf_raw).map_err(|e| format!("Manifest bị lỗi: {}", e))?;
    if mf.project_fingerprint != compute_project_fingerprint(project_root) {
        return Err("Giao dịch không thuộc dự án hiện tại.".into());
    }

    let Some(fe) = mf.files.iter().find(|f| f.rel_path == rel_path) else {
        return Err(format!(
            "Không tìm thấy file {} trong mốc #{}.",
            rel_path, mf.sequence_number
        ));
    };
    let Some(target_abs) = resolve_safe_subpath(project_root, &fe.rel_path) else {
        return Err(format!("Đường dẫn không an toàn: {}", fe.rel_path));
    };

    if before_change {
        if fe.existed_before {
            let src = tx_dir.join("files_before").join(&fe.rel_path);
            if !src.is_file() {
                return Err(format!("Thiếu bản sao lưu trước vá cho {}", fe.rel_path));
            }
            atomic_copy_file(&src, &target_abs)?;
            Ok(format!(
                "Đã khôi phục {} về trạng thái TRƯỚC Lần #{}.",
                fe.rel_path, mf.sequence_number
            ))
        } else {
            if target_abs.is_file() {
                fs::remove_file(&target_abs)
                    .map_err(|e| format!("Lỗi xóa file phát sinh {}: {}", fe.rel_path, e))?;
                cleanup_empty_parents(project_root, target_abs.parent());
            }
            Ok(format!(
                "Đã xóa file tạo mới {} (quay về TRƯỚC Lần #{}).",
                fe.rel_path, mf.sequence_number
            ))
        }
    } else {
        let src = tx_dir.join("files_after").join(&fe.rel_path);
        if !src.is_file() {
            return Err(format!("Thiếu bản sao lưu sau vá cho {}", fe.rel_path));
        }
        atomic_copy_file(&src, &target_abs)?;
        Ok(format!(
            "Đã khôi phục {} về đúng trạng thái SAU Lần #{}.",
            fe.rel_path, mf.sequence_number
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::healer::{TAG_END, TAG_START};
    use crate::core::patch_engine::scan_payload_against_project;

    #[test]
    fn test_commit_and_rewind_to_nth() {
        let tmp = std::env::temp_dir().join(format!(
            "smartpatch_rs_test_{}",
            Local::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        fs::create_dir_all(&tmp).unwrap();
        let demo = tmp.join("hello.txt");
        fs::write(&demo, "v0\n").unwrap();

        let p1 = format!("{} hello.txt@@\nv1\n{} hello.txt@@\n", TAG_START, TAG_END);
        let (mut items1, _, _) = scan_payload_against_project(&tmp, &p1);
        let c1 = commit_transaction(&tmp, &mut items1, "lan 1");
        assert_eq!(c1.committed_count, 1);
        let tx1_id = c1.manifest.unwrap().transaction_id;

        update_transaction_note(&tmp, &tx1_id, "ghi chu moi").unwrap();
        let (before, after) = read_transaction_file_snapshots(&tmp, &tx1_id, "hello.txt").unwrap();
        assert_eq!(before, "v0\n");
        assert_eq!(after, "v1\n");

        let p2 = format!("{} hello.txt@@\nv2\n{} hello.txt@@\n", TAG_START, TAG_END);
        let (mut items2, _, _) = scan_payload_against_project(&tmp, &p2);
        let c2 = commit_transaction(&tmp, &mut items2, "lan 2");
        assert_eq!(c2.committed_count, 1);
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v2\n");

        restore_single_file_from_tx(&tmp, &tx1_id, "hello.txt", false).unwrap();
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v1\n");

        let (undone, _, _) = rewind_to_transaction(&tmp, &tx1_id, false).unwrap();
        assert_eq!(undone, 1);
        assert_eq!(fs::read_to_string(&demo).unwrap(), "v1\n");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_pre_rewind_external_disk_change_detection() {
        let tmp = std::env::temp_dir().join(format!(
            "smartpatch_rs_ext_{}",
            Local::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        fs::create_dir_all(&tmp).unwrap();
        let demo = tmp.join("app.ts");
        fs::write(&demo, "v0\n").unwrap();

        let p1 = format!("{} app.ts@@\nv1\n{} app.ts@@\n", TAG_START, TAG_END);
        let (mut items1, _, _) = scan_payload_against_project(&tmp, &p1);
        let c1 = commit_transaction(&tmp, &mut items1, "lan 1");
        let tx1_id = c1.manifest.unwrap().transaction_id;

        // Simulate external manual edit in IDE
        fs::write(&demo, "v1_manual_edit\n").unwrap();

        let impact = inspect_rewind_impact(&tmp, &tx1_id, true).unwrap();
        assert_eq!(impact.affected_milestones, 1);
        assert_eq!(impact.externally_modified, vec!["app.ts".to_string()]);

        let (ms_after, disk_now) = read_transaction_file_vs_disk(&tmp, &tx1_id, "app.ts").unwrap();
        assert_eq!(ms_after, "v1\n");
        assert_eq!(disk_now, "v1_manual_edit\n");

        let _ = fs::remove_dir_all(&tmp);
    }
}

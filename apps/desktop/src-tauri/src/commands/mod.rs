use serde::{Deserialize, Serialize};
use smartpatch_core::bundler::{
    apply_auto_skeleton_fallback, build_file_tree, build_single_bundle_with_options,
    bundle_selected_files_with_options, ELITE_V4_PROMPT_VERBATIM,
};
use smartpatch_core::clipboard::{read_clipboard_text, write_clipboard_text, ClipboardMode};
use smartpatch_core::config::{canonical_key, canonical_project_path, save_app_config};
use smartpatch_core::detector::detect_project_profile;
use smartpatch_core::encoding::read_file_safely;
use smartpatch_core::fuzzy_locator::locate_fuzzy_candidates;
use smartpatch_core::history::{
    commit_transaction, compute_text_sha256, create_safety_backup_snapshot, inspect_rewind_impact,
    list_transactions, read_transaction_file_snapshots, read_transaction_file_vs_disk,
    restore_single_file_from_tx, rewind_to_transaction, update_transaction_note, CommitOutcome,
    RewindImpact,
};
use smartpatch_core::models::{
    estimate_tokens, AppConfig, AutoSkeletonResult, DiffLine, DiffStats, FileEntry, FuzzyCandidate,
    ProjectProfile, ProjectRuleConfig, RelatedOutlineSuggestion, RestoreItem, SecretAction,
    SecretFinding, SideBySideRow, ThemeMode, TransactionManifest,
};
use smartpatch_core::patch_engine::{
    build_ai_fix_prompt, build_side_by_side_rows, build_structured_diff, build_surgical_fix_prompt,
    generate_unified_diff, rebuild_item_from_blocks, scan_payload_against_project,
};
use smartpatch_core::relations::suggest_related_outlines as compute_related_outlines;
use smartpatch_core::scanner::{
    collect_extension_counts, is_image_ext, list_images_in_dir_direct,
    match_files_with_disk_fallback, scan_image_folder_summaries, scan_images_in_dir,
    scan_project_files_preserving, ImageFolderSummary, PathQueryMatchResult,
};
use smartpatch_core::secrets::scan_files_for_secrets;
use smartpatch_core::skeleton::{extract_file_outline, is_outline_supported_ext};
use smartpatch_core::visual_bundler::{
    encode_image_preview_data_url, generate_visual_bundle_pdf, VisualBundleItem,
    VisualBundleOptions,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;
use tauri::{AppHandle, State};

use crate::state::{AppState, WatcherStatus};
use crate::watcher::start_project_watcher;

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceSnapshot {
    pub project_root: Option<String>,
    pub config: AppConfig,
    pub rules: ProjectRuleConfig,
    pub profile: ProjectProfile,
    pub files: Vec<FileEntry>,
    pub ext_counts: Vec<(String, usize, bool)>,
    pub pasted_blocks: Vec<String>,
    pub restore_items: Vec<RestoreItem>,
    pub transactions: Vec<TransactionManifest>,
    pub watcher_status: WatcherStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilePreviewResult {
    pub rel_path: String,
    pub content: String,
    pub lines: usize,
    pub tokens: usize,
    pub is_outline: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScanPayloadResponse {
    pub items: Vec<RestoreItem>,
    pub pasted_blocks: Vec<String>,
    pub auto_healed_fixes: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VisualImageInput {
    pub abs_path: String,
    pub rel_path: String,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct VisualImageMeta {
    pub abs_path: String,
    pub rel_path: String,
    pub filename: String,
    pub extension: String,
    pub size: u64,
    pub modified_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BundleActionResponse {
    pub status: String,
    pub message: String,
    pub bytes: usize,
    pub estimated_tokens: usize,
    pub secrets_found: Vec<SecretFinding>,
    pub created_files: Vec<String>,
    pub visual_pdf_path: Option<String>,
    pub visual_image_count: usize,
    pub visual_pdf_bytes: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scanned_images: Vec<VisualImageMeta>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub image_folders: Vec<ImageFolderSummary>,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unmatched_paths: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_data_url: Option<String>,
}

impl BundleActionResponse {
    fn base(status: &str, message: String) -> Self {
        Self {
            status: status.into(),
            message,
            bytes: 0,
            estimated_tokens: 0,
            secrets_found: Vec::new(),
            created_files: Vec::new(),
            visual_pdf_path: None,
            visual_image_count: 0,
            visual_pdf_bytes: 0,
            scanned_images: Vec::new(),
            image_folders: Vec::new(),
            truncated: false,
            unmatched_paths: Vec::new(),
            preview_data_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TxDiffResponse {
    pub lines: Vec<DiffLine>,
    pub sbs: Vec<SideBySideRow>,
    pub stats: DiffStats,
    pub hunk_indices: Vec<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RewindResponse {
    pub undone_milestones: usize,
    pub restored_files: usize,
    pub deleted_files: usize,
    pub safety_snapshot_path: Option<String>,
}

fn file_modified_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn build_visual_meta(
    root: &Path,
    abs_path: &Path,
    fallback_rel: Option<&str>,
) -> Option<VisualImageMeta> {
    if !abs_path.is_file() {
        return None;
    }
    let filename = abs_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let extension = Path::new(&filename)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if !is_image_ext(&extension) {
        return None;
    }
    let rel_path = abs_path
        .strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            fallback_rel
                .map(|r| r.replace('\\', "/"))
                .unwrap_or_else(|| filename.clone())
        });
    let size = std::fs::metadata(abs_path).map(|m| m.len()).unwrap_or(0);
    let modified_ms = file_modified_ms(abs_path);
    Some(VisualImageMeta {
        abs_path: abs_path.to_string_lossy().to_string(),
        rel_path,
        filename,
        extension,
        size,
        modified_ms,
    })
}

fn glob_match_visual(pattern: &str, text: &str) -> bool {
    let pat = pattern.replace('\\', "/").to_lowercase();
    let txt = text.replace('\\', "/").to_lowercase();
    if !pat.contains('*') && !pat.contains('?') {
        return txt == pat || txt.ends_with(&format!("/{}", pat)) || txt.contains(&pat);
    }
    let p_chars: Vec<char> = pat.chars().collect();
    let t_chars: Vec<char> = txt.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t_chars.len() {
        if pi < p_chars.len() && (p_chars[pi] == '?' || p_chars[pi] == t_chars[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p_chars.len() && p_chars[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p_chars.len() && p_chars[pi] == '*' {
        pi += 1;
    }
    pi == p_chars.len()
}

fn build_snapshot(inner: &crate::state::WorkspaceInner) -> WorkspaceSnapshot {
    let rules = inner
        .project_root
        .as_ref()
        .and_then(|r| inner.config.project_rules.get(&canonical_key(r)).cloned())
        .unwrap_or_default();
    let ext_counts = collect_extension_counts(&inner.files);
    WorkspaceSnapshot {
        project_root: inner
            .project_root
            .as_ref()
            .map(|p| p.to_string_lossy().to_string()),
        config: inner.config.clone(),
        rules,
        profile: inner.profile.clone(),
        files: inner.files.clone(),
        ext_counts,
        pasted_blocks: inner.pasted_blocks.clone(),
        restore_items: inner.restore_items.clone(),
        transactions: inner.transactions.clone(),
        watcher_status: inner.watcher_status.clone(),
    }
}

#[tauri::command]
pub fn get_workspace_snapshot(state: State<'_, AppState>) -> Result<WorkspaceSnapshot, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn open_project(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<WorkspaceSnapshot, String> {
    let raw = PathBuf::from(&path);
    if !raw.is_dir() {
        return Err(format!("Directory does not exist: {}", path));
    }
    let root = canonical_project_path(&raw);
    let root_str = root.to_string_lossy().to_string();

    let (rules, respect_gi) = {
        let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner.config.recent_projects.retain(|p| p != &root_str);
        inner.config.recent_projects.insert(0, root_str.clone());
        inner.config.recent_projects.truncate(12);
        save_app_config(&inner.config);
        let rules = inner
            .config
            .project_rules
            .get(&canonical_key(&root))
            .cloned()
            .unwrap_or_default();
        let gi = rules.respect_gitignore;
        (rules, gi)
    };

    let files = scan_project_files_preserving(&root, &rules, None, None);
    let profile = detect_project_profile(&root, &files);
    let transactions = list_transactions(&root);
    let (watcher, watcher_status) = start_project_watcher(app, root.clone(), respect_gi);

    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    inner.project_root = Some(root);
    inner.files = files;
    inner.profile = profile;
    inner.pasted_blocks.clear();
    inner.restore_items.clear();
    inner.transactions = transactions;
    inner.watcher = watcher;
    inner.watcher_status = watcher_status;

    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn rescan_project(
    state: State<'_, AppState>,
    preserve_selection: bool,
) -> Result<WorkspaceSnapshot, String> {
    let (root, rules, prev_sel, prev_out) = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let Some(root) = inner.project_root.clone() else {
            return Err("No project is open.".into());
        };
        let rules = inner
            .config
            .project_rules
            .get(&canonical_key(&root))
            .cloned()
            .unwrap_or_default();
        let (ps, po) = if preserve_selection && !inner.files.is_empty() {
            (
                Some(
                    inner
                        .files
                        .iter()
                        .map(|f| (f.rel_path.to_lowercase(), f.selected))
                        .collect::<HashMap<_, _>>(),
                ),
                Some(
                    inner
                        .files
                        .iter()
                        .map(|f| (f.rel_path.to_lowercase(), f.outline_selected))
                        .collect::<HashMap<_, _>>(),
                ),
            )
        } else {
            (None, None)
        };
        (root, rules, ps, po)
    };

    let files = scan_project_files_preserving(&root, &rules, prev_sel.as_ref(), prev_out.as_ref());
    let profile = detect_project_profile(&root, &files);
    let transactions = list_transactions(&root);

    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    inner.files = files;
    inner.profile = profile;
    inner.transactions = transactions;
    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn update_file_modes(
    state: State<'_, AppState>,
    updates: Vec<(String, bool, bool)>,
) -> Result<WorkspaceSnapshot, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let map: HashMap<String, (bool, bool)> = updates
        .into_iter()
        .map(|(p, s, o)| (p.to_lowercase(), (s, o)))
        .collect();
    for f in &mut inner.files {
        if let Some(&(sel, out)) = map.get(&f.rel_path.to_lowercase()) {
            f.selected = sel;
            f.outline_selected =
                !f.is_image() && !sel && out && is_outline_supported_ext(&f.extension);
        }
    }
    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn run_auto_skeleton(
    state: State<'_, AppState>,
    budget_tokens: usize,
    pinned_paths: Vec<String>,
) -> Result<(AutoSkeletonResult, WorkspaceSnapshot), String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let pinned: HashSet<String> = pinned_paths.into_iter().map(|s| s.to_lowercase()).collect();
    let res = apply_auto_skeleton_fallback(&mut inner.files, budget_tokens, &pinned);
    inner.config.context_budget_tokens = budget_tokens;
    save_app_config(&inner.config);
    Ok((res, build_snapshot(&inner)))
}

#[tauri::command]
pub fn preview_file(
    state: State<'_, AppState>,
    rel_path: String,
    outline: bool,
) -> Result<FilePreviewResult, String> {
    let abs = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let entry = inner
            .files
            .iter()
            .find(|f| f.rel_path == rel_path)
            .ok_or_else(|| format!("File not found: {}", rel_path))?;
        if entry.is_image() {
            return Err(
                "Image assets are exported to VisualBundle.pdf and have no text preview.".into(),
            );
        }
        entry.abs_path.clone()
    };
    let raw = read_file_safely(&abs).ok_or_else(|| format!("Unable to read {}", rel_path))?;
    let content = if outline {
        extract_file_outline(&rel_path, &raw)
            .unwrap_or_else(|| "// Outline not supported for this file type".into())
    } else {
        raw
    };
    let lines = content.lines().count();
    let tokens = estimate_tokens(content.len() as u64);
    Ok(FilePreviewResult {
        rel_path,
        content,
        lines,
        tokens,
        is_outline: outline,
    })
}

#[tauri::command]
pub fn match_paths_query(
    state: State<'_, AppState>,
    raw_input: String,
) -> Result<PathQueryMatchResult, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let Some(root) = inner.project_root.as_ref() else {
        return Err("No project is open.".into());
    };
    let kb = inner
        .config
        .project_rules
        .get(&canonical_key(root))
        .map(|r| r.large_file_auto_exclude_kb)
        .unwrap_or(100);
    Ok(match_files_with_disk_fallback(&raw_input, &inner.files, root, kb))
}

#[tauri::command]
pub fn apply_path_query_selection(
    state: State<'_, AppState>,
    raw_input: String,
    replace_existing: bool,
) -> Result<WorkspaceSnapshot, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let Some(root) = inner.project_root.clone() else {
        return Err("No project is open.".into());
    };
    let kb = inner
        .config
        .project_rules
        .get(&canonical_key(&root))
        .map(|r| r.large_file_auto_exclude_kb)
        .unwrap_or(100);
    let res = match_files_with_disk_fallback(&raw_input, &inner.files, &root, kb);
    let hits: HashSet<usize> = res.matched_indices.into_iter().collect();
    for (i, f) in inner.files.iter_mut().enumerate() {
        if hits.contains(&i) {
            f.selected = true;
            f.outline_selected = false;
        } else if replace_existing {
            f.selected = false;
        }
    }
    let mut existing: HashSet<String> = inner
        .files
        .iter()
        .map(|f| f.rel_path.to_lowercase())
        .collect();
    for mut df in res.disk_fallback_files {
        if existing.insert(df.rel_path.to_lowercase()) {
            df.selected = true;
            inner.files.push(df);
        }
    }
    inner
        .files
        .sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn scan_selected_secrets(state: State<'_, AppState>) -> Result<Vec<SecretFinding>, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let refs: Vec<&FileEntry> = inner
        .files
        .iter()
        .filter(|f| {
            !f.is_image()
                && (f.selected || (f.outline_selected && is_outline_supported_ext(&f.extension)))
        })
        .collect();
    Ok(scan_files_for_secrets(&refs))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn execute_bundle_action(
    state: State<'_, AppState>,
    target: String,
    secret_action: SecretAction,
    visual_images: Option<Vec<VisualImageInput>>,
    visual_max_dim: Option<u32>,
    visual_jpeg_quality: Option<u8>,
    visual_folder: Option<String>,
    visual_query: Option<String>,
    visual_limit: Option<usize>,
) -> Result<BundleActionResponse, String> {
    let (root, files, cfg, rules) = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let Some(root) = inner.project_root.clone() else {
            return Err("No project is open.".into());
        };
        let rules = inner
            .config
            .project_rules
            .get(&canonical_key(&root))
            .cloned()
            .unwrap_or_default();
        (root, inner.files.clone(), inner.config.clone(), rules)
    };

    let is_vi = cfg.locale != "en";
    let visual_opts = VisualBundleOptions {
        max_dimension: visual_max_dim.unwrap_or(VisualBundleOptions::default().max_dimension),
        jpeg_quality: visual_jpeg_quality.unwrap_or(VisualBundleOptions::default().jpeg_quality),
    };

    if target == "preview_visual_image" {
        let raw_path = visual_query
            .or(visual_folder)
            .unwrap_or_default();
        let target_path = {
            let p = PathBuf::from(raw_path.trim());
            if p.is_absolute() { p } else { root.join(p) }
        };
        let (data_url, sz) = encode_image_preview_data_url(&target_path, 1400)?;
        let mut resp = BundleActionResponse::base("ok", "ok".into());
        resp.bytes = sz as usize;
        resp.preview_data_url = Some(data_url);
        return Ok(resp);
    }

    if target == "scan_image_folders" {
        let image_folders = scan_image_folder_summaries(&root, &rules);
        let total_images: usize = image_folders.iter().map(|f| f.direct_image_count).sum();
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!(
                    "Tìm thấy {} thư mục chứa {} ảnh.",
                    image_folders.len(),
                    total_images
                )
            } else {
                format!(
                    "Found {} folder(s) containing {} image(s).",
                    image_folders.len(),
                    total_images
                )
            },
        );
        resp.visual_image_count = total_images;
        resp.image_folders = image_folders;
        return Ok(resp);
    }

    if target == "list_visual_dir" {
        let rel_dir = visual_folder.as_deref().unwrap_or("");
        let limit = visual_limit.unwrap_or(500).clamp(1, 3000);
        let (entries, truncated) = list_images_in_dir_direct(&root, rel_dir, limit);
        let scanned_images: Vec<VisualImageMeta> = entries
            .into_iter()
            .map(|e| {
                let modified_ms = file_modified_ms(&e.abs_path);
                VisualImageMeta {
                    abs_path: e.abs_path.to_string_lossy().to_string(),
                    rel_path: e.rel_path,
                    filename: e.filename,
                    extension: e.extension,
                    size: e.size,
                    modified_ms,
                }
            })
            .collect();
        let count = scanned_images.len();
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!("Đã nạp {} ảnh trong thư mục.", count)
            } else {
                format!("Loaded {} image(s) in folder.", count)
            },
        );
        resp.visual_image_count = count;
        resp.scanned_images = scanned_images;
        resp.truncated = truncated;
        return Ok(resp);
    }

    if target == "scan_visual_folder" {
        let target_dir = match visual_folder.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(dir) => {
                let p = PathBuf::from(dir);
                if p.is_absolute() { p } else { root.join(p) }
            }
            None => root.clone(),
        };
        if !target_dir.is_dir() {
            return Err(format!("Folder does not exist: {}", target_dir.display()));
        }
        let limit = visual_limit.unwrap_or(200).clamp(1, 2000);
        let (entries, truncated) = scan_images_in_dir(&root, &target_dir, &rules, limit);
        let scanned_images: Vec<VisualImageMeta> = entries
            .into_iter()
            .map(|e| {
                let modified_ms = file_modified_ms(&e.abs_path);
                VisualImageMeta {
                    abs_path: e.abs_path.to_string_lossy().to_string(),
                    rel_path: e.rel_path,
                    filename: e.filename,
                    extension: e.extension,
                    size: e.size,
                    modified_ms,
                }
            })
            .collect();
        let count = scanned_images.len();
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!("Đã quét {} ảnh trong thư mục.", count)
            } else {
                format!("Scanned {} image(s) from folder.", count)
            },
        );
        resp.visual_image_count = count;
        resp.scanned_images = scanned_images;
        resp.truncated = truncated;
        return Ok(resp);
    }

    if target == "resolve_visual_paths" {
        let raw_query = visual_query.unwrap_or_default();
        let limit = visual_limit.unwrap_or(200).clamp(1, 2000);
        let mut scanned_images = Vec::new();
        let mut unmatched_paths = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut pool_cache: Option<(Vec<FileEntry>, bool)> = None;
        let mut truncated = false;

        for raw_line in raw_query.lines() {
            let stripped = raw_line.trim().trim_start_matches(|c| {
                matches!(c, '│' | '├' | '└' | '─' | '•' | '+' | '-' | '>' | ' ')
            });
            let clean = stripped
                .trim()
                .trim_matches(|c| matches!(c, '`' | '"' | '\'' | ',' | ';' | ' '));
            if clean.is_empty() {
                continue;
            }
            if scanned_images.len() >= limit {
                truncated = true;
                break;
            }

            if clean.contains('*') || clean.contains('?') {
                let (pool, pool_trunc) = pool_cache
                    .get_or_insert_with(|| scan_images_in_dir(&root, &root, &rules, 3000));
                if *pool_trunc {
                    truncated = true;
                }
                let mut matched_any = false;
                for entry in pool.iter() {
                    if glob_match_visual(clean, &entry.rel_path) {
                        matched_any = true;
                        let key = entry.abs_path.to_string_lossy().to_lowercase();
                        if seen.insert(key) {
                            if scanned_images.len() >= limit {
                                truncated = true;
                                break;
                            }
                            let modified_ms = file_modified_ms(&entry.abs_path);
                            scanned_images.push(VisualImageMeta {
                                abs_path: entry.abs_path.to_string_lossy().to_string(),
                                rel_path: entry.rel_path.clone(),
                                filename: entry.filename.clone(),
                                extension: entry.extension.clone(),
                                size: entry.size,
                                modified_ms,
                            });
                        }
                    }
                }
                if !matched_any {
                    unmatched_paths.push(clean.to_string());
                }
                continue;
            }

            let candidate = {
                let p = PathBuf::from(clean);
                if p.is_absolute() { p } else { root.join(p) }
            };
            if candidate.is_dir() {
                let remaining = limit.saturating_sub(scanned_images.len());
                let (dir_entries, dir_trunc) =
                    scan_images_in_dir(&root, &candidate, &rules, remaining);
                if dir_trunc {
                    truncated = true;
                }
                for entry in dir_entries {
                    let key = entry.abs_path.to_string_lossy().to_lowercase();
                    if seen.insert(key) {
                        let modified_ms = file_modified_ms(&entry.abs_path);
                        scanned_images.push(VisualImageMeta {
                            abs_path: entry.abs_path.to_string_lossy().to_string(),
                            rel_path: entry.rel_path,
                            filename: entry.filename,
                            extension: entry.extension,
                            size: entry.size,
                            modified_ms,
                        });
                    }
                }
                continue;
            }

            if let Some(meta) = build_visual_meta(&root, &candidate, Some(clean)) {
                let key = meta.abs_path.to_lowercase();
                if seen.insert(key) {
                    scanned_images.push(meta);
                }
            } else {
                unmatched_paths.push(clean.to_string());
            }
        }

        let count = scanned_images.len();
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!("Đã khớp {} ảnh từ đường dẫn.", count)
            } else {
                format!("Resolved {} image(s) from paths.", count)
            },
        );
        resp.visual_image_count = count;
        resp.scanned_images = scanned_images;
        resp.truncated = truncated;
        resp.unmatched_paths = unmatched_paths;
        return Ok(resp);
    }

    let selected: Vec<&FileEntry> = files
        .iter()
        .filter(|f| !f.is_image() && f.selected)
        .collect();
    let outlines: Vec<&FileEntry> = files
        .iter()
        .filter(|f| {
            !f.is_image()
                && !f.selected
                && f.outline_selected
                && is_outline_supported_ext(&f.extension)
        })
        .collect();

    let visual_items: Vec<VisualBundleItem> = visual_images
        .unwrap_or_default()
        .into_iter()
        .filter(|v| !v.abs_path.trim().is_empty())
        .map(|v| {
            let abs = PathBuf::from(&v.abs_path);
            let rel = if v.rel_path.trim().is_empty() {
                abs.strip_prefix(&root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| v.abs_path.replace('\\', "/"))
            } else {
                v.rel_path.replace('\\', "/")
            };
            VisualBundleItem {
                abs_path: abs,
                rel_path: rel,
                note: v.note.filter(|n| !n.trim().is_empty()),
            }
        })
        .collect();
    let attached_image_rels: Vec<String> =
        visual_items.iter().map(|v| v.rel_path.clone()).collect();

    if target == "visual_pdf" {
        if visual_items.is_empty() {
            return Err(if is_vi {
                "Chưa chọn ảnh nào để xuất VisualBundle.pdf.".into()
            } else {
                "No image files selected for VisualBundle.pdf.".into()
            });
        }
        let res = generate_visual_bundle_pdf(&root, &visual_items, None, visual_opts)?;
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!("Đã xuất {} ảnh ra WWtxt/VisualBundle.pdf.", res.image_count)
            } else {
                format!(
                    "Exported {} image(s) to WWtxt/VisualBundle.pdf.",
                    res.image_count
                )
            },
        );
        resp.bytes = res.pdf_bytes as usize;
        resp.created_files = vec!["VisualBundle.pdf".into()];
        resp.visual_pdf_path = Some(res.pdf_path.to_string_lossy().to_string());
        resp.visual_image_count = res.image_count;
        resp.visual_pdf_bytes = res.pdf_bytes;
        return Ok(resp);
    }

    if target == "tree" {
        if selected.is_empty() {
            return Err(if is_vi {
                "Chưa chọn tệp nào để copy cây thư mục.".into()
            } else {
                "No files selected for tree copy.".into()
            });
        }
        let tree = build_file_tree(&root, &selected);
        write_clipboard_text(&tree, ClipboardMode::Gui, false).map_err(|e| e.to_string())?;
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!("Đã copy cây thư mục ({} tệp).", selected.len())
            } else {
                format!("Copied directory tree ({} files).", selected.len())
            },
        );
        resp.bytes = tree.len();
        resp.estimated_tokens = estimate_tokens(tree.len() as u64);
        return Ok(resp);
    }

    if target == "tree_prompt" {
        let mut tree_files: Vec<&FileEntry> = files
            .iter()
            .filter(|f| {
                f.selected
                    || (!f.is_image()
                        && f.outline_selected
                        && is_outline_supported_ext(&f.extension))
            })
            .collect();
        if tree_files.is_empty() {
            return Err(if is_vi {
                "Chưa chọn tệp nào để copy Cây thư mục + Prompt.".into()
            } else {
                "No files selected for Copy Tree + Prompt.".into()
            });
        }
        tree_files.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
        let tree = build_file_tree(&root, &tree_files);
        let combined = format!("{}\n\n{}", tree, ELITE_V4_PROMPT_VERBATIM);
        write_clipboard_text(&combined, ClipboardMode::Gui, false).map_err(|e| e.to_string())?;
        let mut resp = BundleActionResponse::base(
            "ok",
            if is_vi {
                format!(
                    "Đã copy cây thư mục ({} tệp) + Prompt Elite V4.0.",
                    tree_files.len()
                )
            } else {
                format!(
                    "Copied directory tree ({} files) + Elite V4.0 Prompt.",
                    tree_files.len()
                )
            },
        );
        resp.bytes = combined.len();
        resp.estimated_tokens = estimate_tokens(combined.len() as u64);
        return Ok(resp);
    }

    if target == "wwtxt" {
        if selected.is_empty() && outlines.is_empty() && !visual_items.is_empty() {
            let res = generate_visual_bundle_pdf(&root, &visual_items, None, visual_opts)?;
            let mut resp = BundleActionResponse::base(
                "ok",
                if is_vi {
                    format!("Đã xuất {} ảnh ra WWtxt/VisualBundle.pdf.", res.image_count)
                } else {
                    format!(
                        "Exported {} image(s) to WWtxt/VisualBundle.pdf.",
                        res.image_count
                    )
                },
            );
            resp.bytes = res.pdf_bytes as usize;
            resp.created_files = vec!["VisualBundle.pdf".into()];
            resp.visual_pdf_path = Some(res.pdf_path.to_string_lossy().to_string());
            resp.visual_image_count = res.image_count;
            resp.visual_pdf_bytes = res.pdf_bytes;
            return Ok(resp);
        }

        return match bundle_selected_files_with_options(
            &root,
            &selected,
            &outlines,
            &attached_image_rels,
            cfg.max_bundle_kb,
            cfg.include_handoff,
            secret_action,
        ) {
            Ok((mut created, secrets_found)) => {
                let bytes: usize = created
                    .iter()
                    .filter_map(|n| std::fs::metadata(root.join("WWtxt").join(n)).ok())
                    .map(|m| m.len() as usize)
                    .sum();
                let mut visual_pdf_path = None;
                let mut visual_image_count = 0usize;
                let mut visual_pdf_bytes = 0u64;

                if !visual_items.is_empty() {
                    let vres =
                        generate_visual_bundle_pdf(&root, &visual_items, None, visual_opts)?;
                    visual_pdf_path = Some(vres.pdf_path.to_string_lossy().to_string());
                    visual_image_count = vres.image_count;
                    visual_pdf_bytes = vres.pdf_bytes;
                    created.push("VisualBundle.pdf".into());
                }

                let mut resp = BundleActionResponse::base(
                    "ok",
                    if is_vi {
                        format!("Đã xuất ra WWtxt/{}", created.join(", "))
                    } else {
                        format!("Exported to WWtxt/{}", created.join(", "))
                    },
                );
                resp.bytes = bytes;
                resp.estimated_tokens = estimate_tokens(bytes as u64);
                resp.secrets_found = secrets_found;
                resp.created_files = created;
                resp.visual_pdf_path = visual_pdf_path;
                resp.visual_image_count = visual_image_count;
                resp.visual_pdf_bytes = visual_pdf_bytes;
                Ok(resp)
            }
            Err((msg, secrets_found)) => {
                let status = if secrets_found.is_empty() {
                    "error"
                } else {
                    "secrets_blocked"
                };
                let mut resp = BundleActionResponse::base(status, msg);
                resp.secrets_found = secrets_found;
                Ok(resp)
            }
        };
    }

    match build_single_bundle_with_options(
        &root,
        &selected,
        &outlines,
        &attached_image_rels,
        cfg.include_handoff,
        secret_action,
    ) {
        Ok(out) => {
            write_clipboard_text(&out.text, ClipboardMode::Gui, false)
                .map_err(|e| e.to_string())?;
            let bytes = out.text.len();
            let mut resp = BundleActionResponse::base(
                "ok",
                if is_vi {
                    format!(
                        "Đã copy {} tệp Full + {} tệp Khung mã vào Clipboard.",
                        out.full_files, out.outline_files
                    )
                } else {
                    format!(
                        "Copied {} full + {} outline files to clipboard.",
                        out.full_files, out.outline_files
                    )
                },
            );
            resp.bytes = bytes;
            resp.estimated_tokens = estimate_tokens(bytes as u64);
            resp.secrets_found = out.secrets_found;
            Ok(resp)
        }
        Err((msg, secrets_found)) => {
            let status = if secrets_found.is_empty() {
                "error"
            } else {
                "secrets_blocked"
            };
            let mut resp = BundleActionResponse::base(status, msg);
            resp.secrets_found = secrets_found;
            Ok(resp)
        }
    }
}

#[tauri::command]
pub fn paste_payload_block(
    state: State<'_, AppState>,
    append: bool,
    explicit_text: Option<String>,
) -> Result<ScanPayloadResponse, String> {
    let text = match explicit_text {
        Some(t) => t,
        None => read_clipboard_text(ClipboardMode::Gui).map_err(|e| e.to_string())?,
    };
    let clean = text.trim().to_string();
    if clean.is_empty() {
        return Err("Payload is empty.".into());
    }

    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let Some(root) = inner.project_root.clone() else {
        return Err("No project is open.".into());
    };
    if append {
        if !inner.pasted_blocks.iter().any(|b| b == &clean) {
            inner.pasted_blocks.push(clean);
        }
    } else {
        inner.pasted_blocks = vec![clean];
    }

    let combined = inner.pasted_blocks.join("\n\n");
    let (items, fixes, warnings) = scan_payload_against_project(&root, &combined);
    inner.restore_items = items.clone();
    Ok(ScanPayloadResponse {
        items,
        pasted_blocks: inner.pasted_blocks.clone(),
        auto_healed_fixes: fixes,
        warnings,
    })
}

#[tauri::command]
pub fn remove_payload_block(
    state: State<'_, AppState>,
    index: Option<usize>,
) -> Result<ScanPayloadResponse, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let Some(root) = inner.project_root.clone() else {
        return Err("No project is open.".into());
    };
    match index {
        Some(i) if i < inner.pasted_blocks.len() => {
            inner.pasted_blocks.remove(i);
        }
        None => {
            inner.pasted_blocks.clear();
        }
        _ => {}
    }

    if inner.pasted_blocks.is_empty() {
        inner.restore_items.clear();
        return Ok(ScanPayloadResponse {
            items: Vec::new(),
            pasted_blocks: Vec::new(),
            auto_healed_fixes: 0,
            warnings: Vec::new(),
        });
    }

    let combined = inner.pasted_blocks.join("\n\n");
    let (items, fixes, warnings) = scan_payload_against_project(&root, &combined);
    inner.restore_items = items.clone();
    Ok(ScanPayloadResponse {
        items,
        pasted_blocks: inner.pasted_blocks.clone(),
        auto_healed_fixes: fixes,
        warnings,
    })
}

#[tauri::command]
pub fn toggle_patch_item_or_block(
    state: State<'_, AppState>,
    item_idx: usize,
    item_selected: Option<bool>,
    block_idx: Option<usize>,
    block_enabled: Option<bool>,
) -> Result<Vec<RestoreItem>, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let item = inner
        .restore_items
        .get_mut(item_idx)
        .ok_or_else(|| "Patch item index out of range.".to_string())?;

    if let Some(sel) = item_selected {
        if item.status.allow_apply() {
            item.selected = sel;
        }
    }
    if let (Some(bi), Some(en)) = (block_idx, block_enabled) {
        if let Some(blk) = item.block_results.get_mut(bi) {
            if !blk.status.is_failed() {
                blk.enabled = en;
                rebuild_item_from_blocks(item);
                item.selected = item.status.auto_select();
            }
        }
    }
    Ok(inner.restore_items.clone())
}

#[tauri::command]
pub fn select_patch_items_mode(
    state: State<'_, AppState>,
    mode: String,
) -> Result<Vec<RestoreItem>, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    for it in &mut inner.restore_items {
        it.selected = match mode.as_str() {
            "safe" => it.status.auto_select(),
            "all_valid" => it.status.allow_apply(),
            _ => false,
        };
    }
    Ok(inner.restore_items.clone())
}

#[tauri::command]
pub fn commit_patch_queue(
    state: State<'_, AppState>,
    note: String,
) -> Result<(CommitOutcome, WorkspaceSnapshot), String> {
    let (root, mut items) = {
        let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let Some(root) = inner.project_root.clone() else {
            return Err("No project is open.".into());
        };
        let planned: Vec<(String, String)> = inner
            .restore_items
            .iter()
            .filter(|i| i.selected && i.status.allow_apply())
            .map(|i| (i.rel_path.clone(), compute_text_sha256(&i.final_content)))
            .collect();
        inner.register_self_writes(&planned);
        (root, inner.restore_items.clone())
    };

    let outcome = commit_transaction(&root, &mut items, &note);
    let transactions = list_transactions(&root);

    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    if outcome.errors.is_empty() && outcome.manifest.is_some() {
        inner.pasted_blocks.clear();
        inner.restore_items.clear();
    } else {
        inner.restore_items = items;
    }
    inner.transactions = transactions;
    Ok((outcome, build_snapshot(&inner)))
}

#[tauri::command]
pub fn copy_patch_fix_prompt(
    state: State<'_, AppState>,
    surgical: bool,
    item_idx: Option<usize>,
) -> Result<String, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let targets: Vec<&RestoreItem> = match item_idx {
        Some(i) => inner.restore_items.get(i).into_iter().collect(),
        None => inner
            .restore_items
            .iter()
            .filter(|it| it.status.is_failed())
            .collect(),
    };
    if targets.is_empty() {
        return Err("No failed items to generate fix prompt for.".into());
    }
    let prompt = if surgical {
        build_surgical_fix_prompt(&targets)
    } else {
        build_ai_fix_prompt(&targets)
    };
    let is_vi = inner.config.locale != "en";
    write_clipboard_text(&prompt, ClipboardMode::Gui, false).map_err(|e| e.to_string())?;
    Ok(if is_vi {
        format!(
            "Đã copy {} Fix Prompt ({} tệp, ~{} token).",
            if surgical { "Surgical" } else { "Toàn Tệp" },
            targets.len(),
            estimate_tokens(prompt.len() as u64)
        )
    } else {
        format!(
            "Copied {} Fix Prompt ({} file(s), ~{} tokens).",
            if surgical { "Surgical" } else { "Full" },
            targets.len(),
            estimate_tokens(prompt.len() as u64)
        )
    })
}

#[tauri::command]
pub fn copy_item_unified_diff(state: State<'_, AppState>, item_idx: usize) -> Result<String, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let is_vi = inner.config.locale != "en";
    let it = inner
        .restore_items
        .get(item_idx)
        .ok_or_else(|| "Item not found.".to_string())?;
    let diff = generate_unified_diff(&it.rel_path, &it.original_content, &it.final_content);
    if diff.is_empty() {
        return Err(if is_vi {
            "Không có khác biệt nào để copy.".into()
        } else {
            "No differences to copy.".into()
        });
    }
    write_clipboard_text(&diff, ClipboardMode::Gui, false).map_err(|e| e.to_string())?;
    Ok(if is_vi {
        format!("Đã copy Unified Diff của {}.", it.rel_path)
    } else {
        format!("Copied unified diff for {}.", it.rel_path)
    })
}

#[tauri::command]
pub fn inspect_tx_diff(
    state: State<'_, AppState>,
    tx_id: String,
    rel_path: String,
    compare_vs_disk: bool,
) -> Result<TxDiffResponse, String> {
    let root = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?
    };
    let (left, right) = if compare_vs_disk {
        read_transaction_file_vs_disk(&root, &tx_id, &rel_path)?
    } else {
        read_transaction_file_snapshots(&root, &tx_id, &rel_path)?
    };
    let (lines, stats) = build_structured_diff(&left, &right);
    let hunk_indices: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == smartpatch_core::models::DiffLineKind::Hunk)
        .map(|(i, _)| i)
        .collect();
    let sbs = build_side_by_side_rows(&lines);
    Ok(TxDiffResponse {
        lines,
        sbs,
        stats,
        hunk_indices,
    })
}

#[tauri::command]
pub fn save_tx_note(
    state: State<'_, AppState>,
    tx_id: String,
    new_note: String,
) -> Result<Vec<TransactionManifest>, String> {
    let root = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?
    };
    update_transaction_note(&root, &tx_id, &new_note)?;
    let txs = list_transactions(&root);
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    inner.transactions = txs.clone();
    Ok(txs)
}

#[tauri::command]
pub fn get_rewind_impact(
    state: State<'_, AppState>,
    tx_id: String,
    before_target: bool,
) -> Result<RewindImpact, String> {
    let root = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?
    };
    inspect_rewind_impact(&root, &tx_id, before_target)
}

#[tauri::command]
pub fn execute_rewind(
    state: State<'_, AppState>,
    tx_id: String,
    before_target: bool,
    create_safety_backup: bool,
) -> Result<(RewindResponse, WorkspaceSnapshot), String> {
    let root = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?
    };
    let impact = inspect_rewind_impact(&root, &tx_id, before_target)?;
    let safety_path = if create_safety_backup {
        let mut all = impact.files_to_restore.clone();
        all.extend(impact.files_to_delete.iter().cloned());
        all.extend(impact.externally_modified.iter().cloned());
        all.sort();
        all.dedup();
        create_safety_backup_snapshot(&root, &all)
            .ok()
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    {
        let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let mut affected = impact.files_to_restore.clone();
        affected.extend(impact.files_to_delete.iter().cloned());
        inner.register_self_paths(&affected);
    }

    let (undone, restored, deleted) = rewind_to_transaction(&root, &tx_id, before_target)?;
    let txs = list_transactions(&root);

    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    inner.transactions = txs;
    Ok((
        RewindResponse {
            undone_milestones: undone,
            restored_files: restored,
            deleted_files: deleted,
            safety_snapshot_path: safety_path,
        },
        build_snapshot(&inner),
    ))
}

#[tauri::command]
pub fn restore_tx_single_file(
    state: State<'_, AppState>,
    tx_id: String,
    rel_path: String,
    before_change: bool,
) -> Result<String, String> {
    let root = {
        let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let root = inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?;
        inner.register_self_paths(&[rel_path.clone()]);
        root
    };
    restore_single_file_from_tx(&root, &tx_id, &rel_path, before_change)
}

#[tauri::command]
pub fn save_project_rules(
    state: State<'_, AppState>,
    rules: ProjectRuleConfig,
) -> Result<WorkspaceSnapshot, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let Some(root) = inner.project_root.clone() else {
        return Err("No project is open.".into());
    };
    inner
        .config
        .project_rules
        .insert(canonical_key(&root), rules);
    save_app_config(&inner.config);
    Ok(build_snapshot(&inner))
}

#[tauri::command]
pub fn set_theme_and_preferences(
    state: State<'_, AppState>,
    theme_mode: Option<ThemeMode>,
    context_budget_tokens: Option<usize>,
    auto_skeleton_enabled: Option<bool>,
    max_bundle_kb: Option<usize>,
    include_handoff: Option<bool>,
    locale: Option<String>,
) -> Result<AppConfig, String> {
    let mut inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    if let Some(m) = theme_mode {
        inner.config.theme_mode = m;
    }
    if let Some(b) = context_budget_tokens {
        inner.config.context_budget_tokens = b;
    }
    if let Some(a) = auto_skeleton_enabled {
        inner.config.auto_skeleton_enabled = a;
    }
    if let Some(kb) = max_bundle_kb {
        inner.config.max_bundle_kb = kb;
    }
    if let Some(h) = include_handoff {
        inner.config.include_handoff = h;
    }
    if let Some(loc) = locale {
        if loc == "vi" || loc == "en" {
            inner.config.locale = loc;
        }
    }
    save_app_config(&inner.config);
    Ok(inner.config.clone())
}

#[tauri::command]
pub fn copy_prompt_template(
    state: State<'_, AppState>,
    learning_mode: bool,
) -> Result<String, String> {
    let is_vi = state
        .inner
        .lock()
        .map(|inner| inner.config.locale != "en")
        .unwrap_or(true);
    let prompt = if learning_mode {
        format!(
            "{}\n\n[LEARNING MODE (EXPLAIN & PATCH): Before the plaintext code block(s), write 3-5 concise bullet points explaining WHY this change solves the problem and the underlying architectural insight. Never place explanations inside the plaintext block.]",
            ELITE_V4_PROMPT_VERBATIM
        )
    } else {
        ELITE_V4_PROMPT_VERBATIM.to_string()
    };
    write_clipboard_text(&prompt, ClipboardMode::Gui, false).map_err(|e| e.to_string())?;
    Ok(match (is_vi, learning_mode) {
        (true, true) => "Đã copy Prompt Học Tập (Explain & Patch V4.0) vào Clipboard.".into(),
        (true, false) => "Đã copy Prompt Chuẩn Elite V4.0 vào Clipboard.".into(),
        (false, true) => "Copied Explain & Patch V4.0 prompt to clipboard.".into(),
        (false, false) => "Copied Elite V4.0 prompt to clipboard.".into(),
    })
}

#[tauri::command]
pub fn open_wwtxt_folder(state: State<'_, AppState>) -> Result<(), String> {
    let root = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?
    };
    let out_dir = root.join("WWtxt");
    let _ = std::fs::create_dir_all(&out_dir);
    let res = if cfg!(windows) {
        Command::new("explorer").arg(&out_dir).spawn()
    } else if cfg!(target_os = "macos") {
        Command::new("open").arg(&out_dir).spawn()
    } else {
        Command::new("xdg-open").arg(&out_dir).spawn()
    };
    res.map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn read_clipboard() -> Result<String, String> {
    read_clipboard_text(ClipboardMode::Gui).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_git_modified_files(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let (root, known_files) = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        let root = inner
            .project_root
            .clone()
            .ok_or_else(|| "No project is open.".to_string())?;
        let map: HashMap<String, String> = inner
            .files
            .iter()
            .map(|f| (f.rel_path.to_lowercase(), f.rel_path.clone()))
            .collect();
        (root, map)
    };

    let mut cmd = Command::new("git");
    cmd.args(["status", "--porcelain", "-uall"]).current_dir(&root);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("Git command failed: {}", e))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "Not a Git repository.".into()
        } else {
            err
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut matched = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for line in stdout.lines() {
        if line.len() < 4 {
            continue;
        }
        let raw_path = line[3..].trim();
        let target = raw_path
            .rsplit_once(" -> ")
            .map(|(_, dst)| dst)
            .unwrap_or(raw_path)
            .trim_matches('"')
            .replace('\\', "/");
        let key = target.to_lowercase();
        if let Some(actual) = known_files.get(&key) {
            if seen.insert(key) {
                matched.push(actual.clone());
            }
        }
    }

    Ok(matched)
}

#[tauri::command]
pub fn inspect_patch_failure(
    state: State<'_, AppState>,
    item_idx: usize,
    block_idx: usize,
) -> Result<Vec<FuzzyCandidate>, String> {
    let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
    let item = inner
        .restore_items
        .get(item_idx)
        .ok_or_else(|| "Patch item index out of range.".to_string())?;
    let blk = item
        .block_results
        .get(block_idx)
        .ok_or_else(|| "Patch block index out of range.".to_string())?;
    let disk_lines: Vec<String> = item
        .original_content
        .lines()
        .map(|s| s.to_string())
        .collect();
    Ok(locate_fuzzy_candidates(&disk_lines, &blk.raw_search, 2))
}

#[tauri::command]
pub fn suggest_related_outlines(
    state: State<'_, AppState>,
) -> Result<Vec<RelatedOutlineSuggestion>, String> {
    let files = {
        let inner = state.inner.lock().map_err(|_| "State lock poisoned")?;
        if inner.project_root.is_none() {
            return Ok(Vec::new());
        }
        inner.files.clone()
    };
    Ok(compute_related_outlines(&files))
}

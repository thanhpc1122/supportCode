use chrono::Local;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

pub use crate::config::{canonical_key, load_app_config, save_app_config};
use crate::encoding::read_file_safely;
use crate::healer::{MARKER_REPLACE, MARKER_SEARCH, TAG_END, TAG_PATCH, TAG_START};
use crate::history::list_transactions;
use crate::models::{estimate_tokens, AutoSkeletonResult, FileEntry, SecretAction, SecretFinding};
pub use crate::scanner::{
    collect_extension_counts, match_files_by_path_queries, match_files_with_disk_fallback,
    matches_folder_rules, normalize_folder_rule, scan_project_files, scan_project_files_preserving,
    PathQueryMatchResult,
};
use crate::secrets::{redact_secrets_in_text, scan_files_for_secrets};
use crate::skeleton::{extract_file_outline, is_outline_supported_ext, is_outline_supported_path};
use crate::visual_bundler::format_attached_images_index;

pub const ELITE_V4_PROMPT_VERBATIM: &str = concat!(
    "# ELITE SMARTPATCH SOFTWARE ENGINEER (V4.0 - ZERO FUZZY MATCH EDITION)\n\n",
    "Act as a senior software architect and deterministic code-patching engineer. Read the supplied codebase before editing, trace dependencies/data flow, identify the root cause, preserve existing architecture where appropriate, and produce complete production-ready changes.\n\n",
    "## 1. COMPLETENESS & SOURCE INTEGRITY\n\n",
    "NEVER use placeholders (`...existing code...`, `TODO`, `pass`, `rest unchanged`, etc.) or omit required code.\n",
    "Preserve raw source exactly: never convert operators/syntax (`||`, `&&`, `<>`, `=>`, `<T>`, `${...}`, JSX, regex, quotes) into Markdown, LaTeX, HTML entities, or typographic characters.\n",
    "Inside the required `plaintext` block, output ONLY protocol tags and literal source code. No explanations or nested code fences.\n",
    "SOURCE LINE-BREAK INTEGRITY: NEVER collapse multiple statements, declarations, comments, or functions onto one physical line. Preserve normal multi-line formatting. NEVER place executable code after a `//` comment on the same line.\n\n",
    "## 2. PATCH FORMAT\n\n",
    "Prefer SMART PATCH for localized changes to existing/large files. Use FULL FILE only for new/small files, files with uncertain disk state across turns, or major (>70%) rewrites.\n\n",
    "FULL FILE:\n",
    "@@WW", "_FILE_START: exact/relative/path.ext@@\n",
    "[complete source from first line to last line]\n",
    "@@WW", "_FILE_END: exact/relative/path.ext@@\n\n",
    "SMART PATCH:\n",
    "@@WW", "_FILE_PATCH: exact/relative/path.ext@@\n",
    "<<<<", " SEARCH\n",
    "[exact original source]\n",
    "==", "==\n",
    "[complete replacement]\n",
    ">>>>", " REPLACE\n\n",
    "## 3. MULTI-TURN STATE & ZERO-ORANGE (EXACT SEARCH) ENFORCEMENT\n\n",
    "LATEST BUNDLE PRIORITY: If multiple code bundles or patches exist in the conversation history, ALWAYS use the MOST RECENTLY supplied bundle (or the exact post-patch state from the immediately preceding turn if no new bundle was uploaded) as the ground truth for `<<<<", " SEARCH`.\n",
    "DO NOT RE-EMIT ALREADY APPLIED PATCHES: In follow-up turns, ONLY output patches for files that require NEW changes in the current turn. Never re-emit patches for files that were already patched and synchronized in previous turns.\n",
    "VERBATIM ANCHORS ONLY: Copy `<<<<", " SEARCH` character-for-character (including exact whitespace, blank lines, and indentation) from the latest ground-truth source. Never reconstruct from memory.\n",
    "WHEN IN DOUBT, USE FULL FILE: If a file is under ~600 lines and its current disk state is ambiguous after multiple conversational turns, output `@@WW", "_FILE_START` (FULL FILE) instead of guessing a `SEARCH` block to guarantee 0% Fuzzy/Orange warnings.\n\n",
    "## 4. PROTOCOL SELF-COLLISION\n\n",
    "When modifying code that itself handles this WW protocol, prevent payload literals from being mistaken for outer transport markers by constructing marker strings safely (e.g. `\"@@WW\" + \"_FILE_START:\"`, `\"<<<<\" + \" SEARCH\"`).\n\n",
    "## 5. SINGLE-BLOCK OUTPUT\n\n",
    "Output ALL generated code and protocol tags inside EXACTLY ONE `plaintext` block in the SAME response, regardless of total line count.\n",
    "NEVER split output into 2 or more `plaintext` blocks, and NEVER ask for \"continue\".\n",
    "Before the code block, state: `Output Plan: 1 code block.`\n\n",
    "## 6. FINAL SELF-CHECK\n\n",
    "Before responding, verify:\n\n",
    "1. Every `<<<<", " SEARCH` matches the latest supplied file state 100% verbatim.\n",
    "2. Every line of `>>>>", " REPLACE` and `FULL FILE` has clean line breaks and zero code after `//` comments.\n",
    "3. Unchanged files from previous turns are NOT redundantly re-patched.\n",
    "4. All patches and full files are contained inside EXACTLY ONE `plaintext` block.\n\n",
    "End with exactly:\n\n",
    "Summary: Modified X files, created Y files across 1 code block.\n\n",
    "## CURRENT WORK REQUEST"
);

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<String>,
}

fn render_tree_node(node: &DirNode, prefix: &str, out: &mut Vec<String>) {
    let total = node.dirs.len() + node.files.len();
    let mut idx = 0usize;
    for (dname, child) in &node.dirs {
        idx += 1;
        let last = idx == total;
        out.push(format!(
            "{}{}{}/",
            prefix,
            if last { "└── " } else { "├── " },
            dname
        ));
        let next_prefix = format!("{}{}", prefix, if last { "    " } else { "│   " });
        render_tree_node(child, &next_prefix, out);
    }
    for fname in &node.files {
        idx += 1;
        let last = idx == total;
        out.push(format!(
            "{}{}{}",
            prefix,
            if last { "└── " } else { "├── " },
            fname
        ));
    }
}

pub fn build_file_tree(project_root: &Path, selected_files: &[&FileEntry]) -> String {
    let mut root = DirNode::default();
    for f in selected_files {
        let parts: Vec<&str> = f.rel_path.split('/').collect();
        let mut cur = &mut root;
        if parts.len() > 1 {
            for dir in &parts[..parts.len() - 1] {
                cur = cur.dirs.entry((*dir).to_string()).or_default();
            }
        }
        if let Some(fname) = parts.last() {
            cur.files.push((*fname).to_string());
        }
    }
    let root_name = project_root
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".into());
    let mut lines = vec![format!("{}/", root_name)];
    render_tree_node(&root, "", &mut lines);
    lines.join("\n")
}

pub fn apply_auto_skeleton_fallback(
    files: &mut [FileEntry],
    budget_tokens: usize,
    pinned_rel_paths: &HashSet<String>,
) -> AutoSkeletonResult {
    let target_threshold = ((budget_tokens as f64) * 0.85).floor() as usize;

    let mut full_bytes: u64 = 0;
    let mut outline_bytes: u64 = 0;
    let mut outline_byte_cache: HashSet<(usize, u64)> = HashSet::new();

    for (idx, f) in files.iter().enumerate() {
        if f.is_image() {
            continue;
        }
        if f.selected {
            full_bytes += f.size;
        } else if f.outline_selected && is_outline_supported_ext(&f.extension) {
            let ob = read_file_safely(&f.abs_path)
                .and_then(|c| extract_file_outline(&f.rel_path, &c))
                .map(|o| o.len() as u64)
                .unwrap_or(0);
            outline_bytes += ob;
            outline_byte_cache.insert((idx, ob));
        }
    }

    let mut converted_paths = Vec::new();
    let mut candidates: Vec<(usize, u64)> = files
        .iter()
        .enumerate()
        .filter(|(_, f)| {
            !f.is_image()
                && f.selected
                && is_outline_supported_ext(&f.extension)
                && !pinned_rel_paths.contains(&f.rel_path.to_lowercase())
        })
        .map(|(i, f)| (i, f.size))
        .collect();
    candidates.sort_by(|a, b| b.1.cmp(&a.1));

    for (idx, size) in candidates {
        let total_tok = estimate_tokens(full_bytes + outline_bytes);
        if total_tok <= target_threshold {
            break;
        }
        let outline_len = read_file_safely(&files[idx].abs_path)
            .and_then(|c| extract_file_outline(&files[idx].rel_path, &c))
            .map(|o| o.len() as u64)
            .unwrap_or(size);
        if outline_len < size {
            files[idx].selected = false;
            files[idx].outline_selected = true;
            full_bytes = full_bytes.saturating_sub(size);
            outline_bytes += outline_len;
            converted_paths.push(files[idx].rel_path.clone());
        }
    }

    let full_tokens = estimate_tokens(full_bytes);
    let outline_tokens = estimate_tokens(outline_bytes);
    AutoSkeletonResult {
        converted_paths,
        full_tokens,
        outline_tokens,
        total_tokens: full_tokens + outline_tokens,
        budget_tokens,
        target_threshold_tokens: target_threshold,
    }
}

fn build_handoff_header(project_root: &Path) -> String {
    let history = list_transactions(project_root);
    if history.is_empty() {
        return String::new();
    }
    let mut lines = vec![
        "================================================================================"
            .to_string(),
        "AI SESSION HANDOFF PASSPORT (LICH SU THAY DOI GAN NHAT)".to_string(),
    ];
    for mf in history.iter().take(5) {
        let touched: Vec<&str> = mf
            .files
            .iter()
            .take(6)
            .map(|f| f.rel_path.as_str())
            .collect();
        let extra = if mf.files.len() > 6 {
            format!(" (+{} file)", mf.files.len() - 6)
        } else {
            String::new()
        };
        let note_str = if mf.note.is_empty() {
            String::new()
        } else {
            format!(" | Note: {}", mf.note)
        };
        lines.push(format!(
            "  - Lan #{} [{}]: {}{} | Files: {}{}",
            mf.sequence_number,
            mf.timestamp,
            mf.summary,
            note_str,
            touched.join(", "),
            extra
        ));
    }
    lines.push(
        "================================================================================\n"
            .to_string(),
    );
    lines.join("\n")
}

fn format_bundle_header(part: usize, handoff: &str) -> String {
    let extra = if part == 1 { handoff } else { "" };
    let sep = concat!("==", "==");
    format!(
        "=== BUNDLED CODE FILES (PART {}) ===\n\
         Generated at: {}\n\
         LUU Y CHO AI:\n\
         1. FULL FILE: {} <path>@@ ... {} <path>@@\n\
         2. SMART PATCH: {} <path>@@ kem cac khoi:\n\
         {}\n[code cu]\n{}\n[code moi]\n{}\n\n{}",
        part,
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        TAG_START,
        TAG_END,
        TAG_PATCH,
        MARKER_SEARCH,
        sep,
        MARKER_REPLACE,
        extra
    )
}

fn format_bundle_file_block(idx: usize, file: &FileEntry, code: &str) -> String {
    format!(
        "\n{sep}\nFILE THU {}: {} ({})\n{} {}@@\n{sep}\n\n{}\n{} {}@@\n\n",
        idx + 1,
        file.filename,
        file.rel_path,
        TAG_START,
        file.rel_path,
        code,
        TAG_END,
        file.rel_path,
        sep = "=".repeat(80),
    )
}

fn format_outline_section_header() -> String {
    format!(
        "\n{sep}\n\
         === RELATED CONTEXT (SYMBOL OUTLINE ONLY - READ-ONLY REFERENCE) ===\n\
         LUU Y CHO AI: Cac file duoi day chi chua chu ky ham/class/type/IPC de tham khao kien truc.\n\
         KHONG patch truc tiep cac file nay tru khi nguoi dung cung cap full source code.\n\
         {sep}\n",
        sep = "=".repeat(80),
    )
}

fn format_outline_file_block(file: &FileEntry, outline: &str) -> String {
    format!(
        "\n--- OUTLINE: {} ---\n{}\n--- END OUTLINE: {} ---\n",
        file.rel_path, outline, file.rel_path
    )
}

fn filter_effective_outline_files<'a>(
    selected_files: &[&FileEntry],
    outline_files: &[&'a FileEntry],
) -> Vec<&'a FileEntry> {
    let full_set: HashSet<String> = selected_files
        .iter()
        .map(|f| f.rel_path.to_lowercase())
        .collect();
    let mut seen: HashSet<String> = HashSet::new();
    let mut result = Vec::new();
    for &f in outline_files {
        let key = f.rel_path.to_lowercase();
        if !full_set.contains(&key)
            && is_outline_supported_path(&f.rel_path)
            && seen.insert(key)
        {
            result.push(f);
        }
    }
    result
}

pub struct BundleBuildOutput {
    pub text: String,
    pub full_files: usize,
    pub outline_files: usize,
    pub secrets_found: Vec<SecretFinding>,
}

pub fn build_single_bundle_with_secrets(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    include_handoff: bool,
    secret_action: SecretAction,
) -> Result<BundleBuildOutput, (String, Vec<SecretFinding>)> {
    build_single_bundle_with_options(
        project_root,
        selected_files,
        outline_files,
        &[],
        include_handoff,
        secret_action,
    )
}

pub fn build_single_bundle_with_options(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    extra_attached_images: &[String],
    include_handoff: bool,
    secret_action: SecretAction,
) -> Result<BundleBuildOutput, (String, Vec<SecretFinding>)> {
    let code_selected: Vec<&FileEntry> = selected_files
        .iter()
        .copied()
        .filter(|f| !f.is_image())
        .collect();
    let mut attached_images: Vec<String> = extra_attached_images.to_vec();
    for f in selected_files.iter().filter(|f| f.is_image()) {
        if !attached_images
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&f.rel_path))
        {
            attached_images.push(f.rel_path.clone());
        }
    }
    let effective_outlines = filter_effective_outline_files(&code_selected, outline_files);
    if code_selected.is_empty() && effective_outlines.is_empty() {
        return Err(("No files selected for bundling.".into(), Vec::new()));
    }

    let mut all_to_scan: Vec<&FileEntry> = code_selected.clone();
    all_to_scan.extend(effective_outlines.iter().copied());
    let secrets_found = scan_files_for_secrets(&all_to_scan);

    if !secrets_found.is_empty() && secret_action == SecretAction::Block {
        return Err((
            format!(
                "Secret Shield blocked bundling: {} potential secret(s) detected.",
                secrets_found.len()
            ),
            secrets_found,
        ));
    }

    let offending_paths: HashSet<String> = if secret_action == SecretAction::Deselect {
        secrets_found
            .iter()
            .map(|s| s.rel_path.to_lowercase())
            .collect()
    } else {
        HashSet::new()
    };

    let filtered_full: Vec<&FileEntry> = code_selected
        .into_iter()
        .filter(|f| !offending_paths.contains(&f.rel_path.to_lowercase()))
        .collect();
    let filtered_outlines: Vec<&FileEntry> = effective_outlines
        .into_iter()
        .filter(|f| !offending_paths.contains(&f.rel_path.to_lowercase()))
        .collect();

    if filtered_full.is_empty() && filtered_outlines.is_empty() {
        return Err((
            "All selected files were deselected due to secrets.".into(),
            secrets_found,
        ));
    }

    let handoff = if include_handoff {
        build_handoff_header(project_root)
    } else {
        String::new()
    };
    let mut out = format_bundle_header(1, &handoff);
    for (idx, file) in filtered_full.iter().enumerate() {
        if let Some(raw_code) = read_file_safely(&file.abs_path) {
            let code = if secret_action == SecretAction::Redact {
                redact_secrets_in_text(&file.rel_path, &raw_code).0
            } else {
                raw_code
            };
            out.push_str(&format_bundle_file_block(idx, file, &code));
        }
    }
    if !filtered_outlines.is_empty() {
        out.push_str(&format_outline_section_header());
        for file in &filtered_outlines {
            if let Some(raw_code) = read_file_safely(&file.abs_path) {
                let code = if secret_action == SecretAction::Redact {
                    redact_secrets_in_text(&file.rel_path, &raw_code).0
                } else {
                    raw_code
                };
                if let Some(outline) = extract_file_outline(&file.rel_path, &code) {
                    out.push_str(&format_outline_file_block(file, &outline));
                }
            }
        }
    }
    if !attached_images.is_empty() {
        out.push_str(&format_attached_images_index(
            &attached_images,
            "VisualBundle.pdf",
        ));
    }

    Ok(BundleBuildOutput {
        text: out,
        full_files: filtered_full.len(),
        outline_files: filtered_outlines.len(),
        secrets_found,
    })
}

pub fn build_single_bundle_text(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    include_handoff: bool,
) -> Result<String, String> {
    build_single_bundle_with_secrets(
        project_root,
        selected_files,
        outline_files,
        include_handoff,
        SecretAction::Allow,
    )
    .map(|o| o.text)
    .map_err(|(e, _)| e)
}

pub fn bundle_selected_files_with_secrets(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    max_kb: usize,
    include_handoff: bool,
    secret_action: SecretAction,
) -> Result<(Vec<String>, Vec<SecretFinding>), (String, Vec<SecretFinding>)> {
    bundle_selected_files_with_options(
        project_root,
        selected_files,
        outline_files,
        &[],
        max_kb,
        include_handoff,
        secret_action,
    )
}

pub fn bundle_selected_files_with_options(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    extra_attached_images: &[String],
    max_kb: usize,
    include_handoff: bool,
    secret_action: SecretAction,
) -> Result<(Vec<String>, Vec<SecretFinding>), (String, Vec<SecretFinding>)> {
    let code_selected: Vec<&FileEntry> = selected_files
        .iter()
        .copied()
        .filter(|f| !f.is_image())
        .collect();
    let mut attached_images: Vec<String> = extra_attached_images.to_vec();
    for f in selected_files.iter().filter(|f| f.is_image()) {
        if !attached_images
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&f.rel_path))
        {
            attached_images.push(f.rel_path.clone());
        }
    }
    let effective_outlines = filter_effective_outline_files(&code_selected, outline_files);
    if code_selected.is_empty() && effective_outlines.is_empty() {
        return Err(("No files selected for bundling.".into(), Vec::new()));
    }

    let mut all_to_scan: Vec<&FileEntry> = code_selected.clone();
    all_to_scan.extend(effective_outlines.iter().copied());
    let secrets_found = scan_files_for_secrets(&all_to_scan);
    if !secrets_found.is_empty() && secret_action == SecretAction::Block {
        return Err((
            format!(
                "Secret Shield blocked export: {} potential secret(s) detected.",
                secrets_found.len()
            ),
            secrets_found,
        ));
    }

    let offending_paths: HashSet<String> = if secret_action == SecretAction::Deselect {
        secrets_found
            .iter()
            .map(|s| s.rel_path.to_lowercase())
            .collect()
    } else {
        HashSet::new()
    };

    let filtered_full: Vec<&FileEntry> = code_selected
        .into_iter()
        .filter(|f| !offending_paths.contains(&f.rel_path.to_lowercase()))
        .collect();
    let filtered_outlines: Vec<&FileEntry> = effective_outlines
        .into_iter()
        .filter(|f| !offending_paths.contains(&f.rel_path.to_lowercase()))
        .collect();

    let out_dir = project_root.join("WWtxt");
    fs::create_dir_all(&out_dir)
        .map_err(|e| (format!("Failed to create WWtxt dir: {}", e), Vec::new()))?;

    if let Ok(rd) = fs::read_dir(&out_dir) {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("CodeBundle_") && name.ends_with(".txt") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    let max_bytes = max_kb.max(50) * 1024;
    let handoff = if include_handoff {
        build_handoff_header(project_root)
    } else {
        String::new()
    };

    let mut part = 1usize;
    let mut created = Vec::new();
    let mut cur_buf = format_bundle_header(part, &handoff);
    let mut header_len = cur_buf.len();
    let mut cur_name = "CodeBundle_Merged.txt".to_string();

    for (idx, file) in filtered_full.iter().enumerate() {
        let Some(raw_code) = read_file_safely(&file.abs_path) else {
            continue;
        };
        let code = if secret_action == SecretAction::Redact {
            redact_secrets_in_text(&file.rel_path, &raw_code).0
        } else {
            raw_code
        };
        let block = format_bundle_file_block(idx, file, &code);

        if cur_buf.len() + block.len() > max_bytes && cur_buf.len() > header_len {
            fs::write(out_dir.join(&cur_name), &cur_buf)
                .map_err(|e| (format!("Failed writing {}: {}", cur_name, e), Vec::new()))?;
            created.push(cur_name);
            part += 1;
            cur_name = format!("CodeBundle_Merged_{}.txt", part);
            cur_buf = format_bundle_header(part, &handoff);
            header_len = cur_buf.len();
        }
        cur_buf.push_str(&block);
    }

    if !filtered_outlines.is_empty() {
        let mut section_header_written = false;
        for file in filtered_outlines {
            let Some(raw_code) = read_file_safely(&file.abs_path) else {
                continue;
            };
            let code = if secret_action == SecretAction::Redact {
                redact_secrets_in_text(&file.rel_path, &raw_code).0
            } else {
                raw_code
            };
            let Some(outline) = extract_file_outline(&file.rel_path, &code) else {
                continue;
            };
            let block = if !section_header_written {
                section_header_written = true;
                format!(
                    "{}{}",
                    format_outline_section_header(),
                    format_outline_file_block(file, &outline)
                )
            } else {
                format_outline_file_block(file, &outline)
            };

            if cur_buf.len() + block.len() > max_bytes && cur_buf.len() > header_len {
                fs::write(out_dir.join(&cur_name), &cur_buf)
                    .map_err(|e| (format!("Failed writing {}: {}", cur_name, e), Vec::new()))?;
                created.push(cur_name);
                part += 1;
                cur_name = format!("CodeBundle_Merged_{}.txt", part);
                cur_buf = format_bundle_header(part, &handoff);
                header_len = cur_buf.len();
                cur_buf.push_str(&format_outline_section_header());
                cur_buf.push_str(&format_outline_file_block(file, &outline));
            } else {
                cur_buf.push_str(&block);
            }
        }
    }

    if !attached_images.is_empty() {
        cur_buf.push_str(&format_attached_images_index(
            &attached_images,
            "VisualBundle.pdf",
        ));
    }
    fs::write(out_dir.join(&cur_name), &cur_buf)
        .map_err(|e| (format!("Failed writing {}: {}", cur_name, e), Vec::new()))?;
    created.push(cur_name);
    Ok((created, secrets_found))
}

pub fn bundle_selected_files(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    max_kb: usize,
    include_handoff: bool,
) -> Result<Vec<String>, String> {
    bundle_selected_files_with_secrets(
        project_root,
        selected_files,
        outline_files,
        max_kb,
        include_handoff,
        SecretAction::Allow,
    )
    .map(|(created, _)| created)
    .map_err(|(e, _)| e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProjectRuleConfig;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use tempfile::tempdir;

    #[test]
    fn test_smart_path_selector() {
        let root = PathBuf::from("D:/Projects/demo");
        let files = vec![
            FileEntry {
                abs_path: root.join("src/main.rs"),
                rel_path: "src/main.rs".into(),
                filename: "main.rs".into(),
                extension: ".rs".into(),
                size: 100,
                selected: false,
                outline_selected: false,
                is_large: false,
                outline_supported: true,
            },
            FileEntry {
                abs_path: root.join("src/core/healer.rs"),
                rel_path: "src/core/healer.rs".into(),
                filename: "healer.rs".into(),
                extension: ".rs".into(),
                size: 200,
                selected: false,
                outline_selected: false,
                is_large: false,
                outline_supported: true,
            },
        ];
        let query = "D:\\Projects\\demo\\src\\main.rs\n├── healer.rs (200 B)\nkhong_ton_tai.rs";
        let (matched, unmatched) = match_files_by_path_queries(query, &files, &root);
        assert_eq!(matched, vec![0, 1]);
        assert_eq!(unmatched, vec!["khong_ton_tai.rs".to_string()]);
    }

    #[test]
    fn test_packages_not_ignored_and_electron_dirs_ignored() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::create_dir_all(tmp.join("packages/ui/src")).unwrap();
        fs::create_dir_all(tmp.join("dist-electron")).unwrap();
        fs::create_dir_all(tmp.join("release")).unwrap();

        fs::write(
            tmp.join("packages/ui/src/Button.tsx"),
            "export const B = () => null;\n",
        )
        .unwrap();
        fs::write(tmp.join("dist-electron/main.js"), "console.log(1);\n").unwrap();
        fs::write(tmp.join("release/app.js"), "console.log(2);\n").unwrap();
        fs::write(tmp.join("bundle.min.js"), "var a=1;").unwrap();
        fs::write(tmp.join("Dockerfile"), "FROM node:20\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let files = scan_project_files(tmp, &rules);
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();

        assert!(rels.contains(&"packages/ui/src/Button.tsx"));
        assert!(rels.contains(&"Dockerfile"));
        assert!(!rels.iter().any(|r| r.starts_with("dist-electron/")));
        assert!(!rels.iter().any(|r| r.starts_with("release/")));
        assert!(!rels.contains(&"bundle.min.js"));
    }

    #[test]
    fn test_gitignore_filtering() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::create_dir_all(tmp.join("local_data")).unwrap();

        fs::write(tmp.join(".gitignore"), "local_data/\n*.secret.json\n").unwrap();
        fs::write(tmp.join("src/index.ts"), "export const x = 1;\n").unwrap();
        fs::write(tmp.join("local_data/vocab.json"), "{}\n").unwrap();
        fs::write(tmp.join("src/keys.secret.json"), "{}\n").unwrap();

        let mut rules = ProjectRuleConfig::default();
        rules.respect_gitignore = true;
        let filtered = scan_project_files(tmp, &rules);
        let rels: Vec<&str> = filtered.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(rels.contains(&"src/index.ts"));
        assert!(!rels.contains(&"local_data/vocab.json"));
        assert!(!rels.contains(&"src/keys.secret.json"));

        rules.respect_gitignore = false;
        let unfiltered = scan_project_files(tmp, &rules);
        let rels2: Vec<&str> = unfiltered.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(rels2.contains(&"local_data/vocab.json"));
        assert!(rels2.contains(&"src/keys.secret.json"));
    }

    #[test]
    fn test_large_file_auto_deselect_guard() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::write(tmp.join("small.json"), "{\"a\": 1}\n").unwrap();
        let big = "a".repeat(5 * 1024);
        fs::write(tmp.join("big.json"), format!("{{\"data\": \"{}\"}}", big)).unwrap();

        let mut rules = ProjectRuleConfig::default();
        rules.large_file_auto_exclude_kb = 2;
        let files = scan_project_files(tmp, &rules);

        let small = files.iter().find(|f| f.rel_path == "small.json").unwrap();
        let large = files.iter().find(|f| f.rel_path == "big.json").unwrap();
        assert!(!small.is_large && small.selected);
        assert!(large.is_large && !large.selected);
    }

    #[test]
    fn test_preserve_selection_across_rescan() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::write(tmp.join("a.ts"), "export const a = 1;\n").unwrap();
        fs::write(tmp.join("b.ts"), "export const b = 2;\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let mut prev = HashMap::new();
        prev.insert("a.ts".to_string(), false);
        prev.insert("b.ts".to_string(), true);

        let mut prev_outline = HashMap::new();
        prev_outline.insert("a.ts".to_string(), true);

        let rescanned =
            scan_project_files_preserving(tmp, &rules, Some(&prev), Some(&prev_outline));
        let a = rescanned.iter().find(|f| f.rel_path == "a.ts").unwrap();
        let b = rescanned.iter().find(|f| f.rel_path == "b.ts").unwrap();
        assert!(!a.selected);
        assert!(a.outline_selected);
        assert!(b.selected);
        assert!(!b.outline_selected);
    }

    #[test]
    fn test_disk_fallback_extensions_gitignore_and_traversal() {
        let dir = tempdir().unwrap();
        let parent = dir.path();
        let root = parent.join("proj");
        fs::create_dir_all(root.join("scripts")).unwrap();
        fs::create_dir_all(root.join("temp")).unwrap();

        fs::write(parent.join("outside.txt"), "secret outside").unwrap();
        fs::write(root.join(".gitignore"), "temp/\n").unwrap();
        fs::write(root.join("scripts/launch_app.vbs"), "MsgBox \"Hi\"\n").unwrap();
        fs::write(root.join("scripts/run"), "#!/bin/sh\necho ok\n").unwrap();
        fs::write(root.join("temp/startup_profile.log"), "boot=12ms\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let scanned = scan_project_files(&root, &rules);
        assert!(scanned.iter().any(|f| f.rel_path == "scripts/launch_app.vbs"));
        assert!(!scanned
            .iter()
            .any(|f| f.rel_path == "temp/startup_profile.log"));
        assert!(!scanned.iter().any(|f| f.rel_path == "scripts/run"));

        let query = "scripts/launch_app.vbs\ntemp/startup_profile.log\nscripts/run\n../outside.txt\ndoes_not_exist.foo";
        let res = match_files_with_disk_fallback(query, &scanned, &root, 100);

        assert_eq!(res.matched_indices.len(), 1);
        assert_eq!(
            scanned[res.matched_indices[0]].rel_path,
            "scripts/launch_app.vbs"
        );

        let fallback_rels: Vec<&str> = res
            .disk_fallback_files
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect();
        assert!(fallback_rels.contains(&"temp/startup_profile.log"));
        assert!(fallback_rels.contains(&"scripts/run"));
        assert!(res.unmatched.contains(&"../outside.txt".to_string()));
        assert!(res.unmatched.contains(&"does_not_exist.foo".to_string()));
    }

    #[test]
    fn test_bundle_full_and_outline_without_duplication() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::write(
            tmp.join("src/main.rs"),
            "pub fn main() {\n    println!(\"full body\");\n}\n",
        )
        .unwrap();
        fs::write(
            tmp.join("src/helper.rs"),
            "pub fn compute(x: i32) -> i32 {\n    let hidden_impl = x + 1;\n    hidden_impl\n}\n",
        )
        .unwrap();

        let rules = ProjectRuleConfig::default();
        let files = scan_project_files(tmp, &rules);
        let main_f = files.iter().find(|f| f.rel_path == "src/main.rs").unwrap();
        let helper_f = files
            .iter()
            .find(|f| f.rel_path == "src/helper.rs")
            .unwrap();

        let bundled =
            build_single_bundle_text(tmp, &[main_f], &[main_f, helper_f], false).unwrap();

        assert!(bundled.contains("println!(\"full body\")"));
        assert!(bundled
            .contains("=== RELATED CONTEXT (SYMBOL OUTLINE ONLY - READ-ONLY REFERENCE) ==="));
        assert!(bundled.contains("--- OUTLINE: src/helper.rs ---"));
        assert!(bundled.contains("pub fn compute(x: i32) -> i32 { ... }"));
        assert!(!bundled.contains("hidden_impl"));
        assert!(!bundled.contains("--- OUTLINE: src/main.rs ---"));
    }

    #[test]
    fn test_auto_skeleton_fallback_reduces_under_budget() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::create_dir_all(tmp.join("src")).unwrap();
        let huge_body = "    let x = 123456789;\n".repeat(400);
        fs::write(
            tmp.join("src/big.rs"),
            format!("pub fn heavy() {{\n{}}}\n", huge_body),
        )
        .unwrap();
        fs::write(tmp.join("src/core.rs"), "pub fn core() {}\n").unwrap();

        let mut files = scan_project_files(tmp, &ProjectRuleConfig::default());
        let mut pinned = HashSet::new();
        pinned.insert("src/core.rs".to_string());

        let res = apply_auto_skeleton_fallback(&mut files, 500, &pinned);
        assert_eq!(res.converted_paths, vec!["src/big.rs".to_string()]);
        let big = files.iter().find(|f| f.rel_path == "src/big.rs").unwrap();
        assert!(!big.selected && big.outline_selected);
    }

    #[test]
    fn test_attached_images_indexed_without_inlining_binary() {
        let dir = tempdir().unwrap();
        let tmp = dir.path();
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::create_dir_all(tmp.join("plots")).unwrap();
        fs::write(tmp.join("src/main.rs"), "fn main() {}\n").unwrap();
        fs::write(
            tmp.join("plots/roc.png"),
            [0x89, b'P', b'N', b'G', 0x00, 0x11, 0x22, 0x33],
        )
        .unwrap();

        let files = scan_project_files(tmp, &ProjectRuleConfig::default());
        assert!(!files.iter().any(|f| f.rel_path == "plots/roc.png"));
        let selected: Vec<&FileEntry> = files.iter().filter(|f| f.selected).collect();
        let out = build_single_bundle_with_options(
            tmp,
            &selected,
            &[],
            &["plots/roc.png".to_string()],
            false,
            SecretAction::Allow,
        )
        .unwrap();

        assert!(out.text.contains("fn main() {}"));
        assert!(out
            .text
            .contains("ATTACHED IMAGES (VISUAL BUNDLE: VisualBundle.pdf)"));
        assert!(out.text.contains("[Image 1/1] Path: plots/roc.png"));
        assert!(!out.text.contains("FILE THU 2: roc.png"));
    }
}

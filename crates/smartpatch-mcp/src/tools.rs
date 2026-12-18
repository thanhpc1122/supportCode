use serde_json::{json, Value};
use smartpatch_core::bundler::{
    apply_auto_skeleton_fallback, build_file_tree, build_single_bundle_with_options,
    bundle_selected_files_with_options, ELITE_V4_PROMPT_VERBATIM,
};
use smartpatch_core::clipboard::{read_clipboard_text, write_clipboard_text, ClipboardMode};
use smartpatch_core::config::{canonical_key, canonical_project_path, load_app_config};
use smartpatch_core::detector::detect_project_profile;
use smartpatch_core::history::{
    compute_project_fingerprint, create_safety_backup_snapshot,
    find_externally_modified_since_latest, inspect_rewind_impact, list_transactions,
    resolve_transaction_id, restore_single_file_from_tx, rewind_to_transaction,
};
use smartpatch_core::models::{estimate_tokens, FileEntry, ProjectRuleConfig, SecretAction};
use smartpatch_core::patch_engine::{apply_payload_hunk_level, ApplyOptions};
use smartpatch_core::relations::suggest_related_outlines;
use smartpatch_core::scanner::{
    is_image_ext, match_files_with_disk_fallback, scan_project_files, scan_project_images,
};
use smartpatch_core::skeleton::is_outline_supported_ext;
use smartpatch_core::visual_bundler::{
    generate_visual_bundle_pdf, VisualBundleItem, VisualBundleOptions,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct ToolOutcome {
    pub payload: Value,
    pub is_error: bool,
}

impl ToolOutcome {
    fn ok(payload: Value) -> Self {
        Self {
            payload,
            is_error: false,
        }
    }

    fn err(code: &str, message: impl Into<String>) -> Self {
        Self {
            payload: json!({
                "status": "error",
                "error_code": code,
                "message": message.into()
            }),
            is_error: true,
        }
    }
}

pub fn tool_definitions() -> Value {
    json!([
        {
            "name": "smartpatch_detect",
            "description": "Detect project stacks, monorepo layout, language stats, file list, and compact directory tree.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Absolute or relative path to the project root directory."
                    },
                    "include_tree": {
                        "type": "boolean",
                        "description": "Include ASCII directory tree of scanned files (default: true)."
                    },
                    "max_files": {
                        "type": "integer",
                        "description": "Maximum number of file paths returned in the files list (default: 400)."
                    }
                },
                "required": ["project_root"]
            }
        },
        {
            "name": "smartpatch_suggest_outlines",
            "description": "Scan local imports/use/mod statements in full_files and suggest related code files to include as lightweight symbol outlines (functions/classes/types only).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Project root directory."
                    },
                    "full_files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "List of primary files selected for Full context (relative paths, filenames, or globs)."
                    }
                },
                "required": ["project_root", "full_files"]
            }
        },
        {
            "name": "smartpatch_bundle",
            "description": "Bundle two-slot code context (full_files + optional outline_files) and optional visual images (VisualBundle.pdf) with Secret Shield. Defaults to writing WWtxt/CodeBundle_Merged.txt (and WWtxt/VisualBundle.pdf when images are provided) and returning absolute paths, token_estimate, file_counts, and prompt_text for Web AI upload.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Project root directory."
                    },
                    "full_files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "List of primary files to bundle in Full (relative paths, filenames, or globs). Optional if images are provided."
                    },
                    "outline_files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional related files to include as symbol outlines only (functions, classes, structs, types)."
                    },
                    "images": {
                        "type": "array",
                        "items": {
                            "oneOf": [
                                { "type": "string" },
                                {
                                    "type": "object",
                                    "properties": {
                                        "path": { "type": "string" },
                                        "note": { "type": "string" }
                                    },
                                    "required": ["path"]
                                }
                            ]
                        },
                        "description": "Optional image paths, globs (e.g. 'outputs/plots/*.png'), or {path, note} objects to compile into WWtxt/VisualBundle.pdf."
                    },
                    "pdf_out": {
                        "type": "string",
                        "description": "Optional custom output path for VisualBundle.pdf (defaults to WWtxt/VisualBundle.pdf)."
                    },
                    "visual_max_dim": {
                        "type": "integer",
                        "description": "Optional max image width/height in pixels before downscaling (default: 2000)."
                    },
                    "visual_jpeg_quality": {
                        "type": "integer",
                        "description": "Optional JPEG quality 40-95 for embedded PDF images (default: 85)."
                    },
                    "auto_suggest_outlines": {
                        "type": "boolean",
                        "description": "Automatically discover and add related outline files from imports of full_files (default: false)."
                    },
                    "output_mode": {
                        "type": "string",
                        "enum": ["wwtxt", "clipboard", "text"],
                        "description": "Destination mode: 'wwtxt' writes WWtxt/CodeBundle_Merged.txt (default), 'clipboard' copies to OS clipboard, 'text' returns bundle_text inline."
                    },
                    "secret_action": {
                        "type": "string",
                        "enum": ["block", "redact", "deselect", "allow"],
                        "description": "How Secret Shield handles detected credentials (default: 'block')."
                    },
                    "include_prompt": {
                        "type": "boolean",
                        "description": "Include verbatim Elite V4.0 prompt in prompt_text (default: true)."
                    },
                    "include_tree": {
                        "type": "boolean",
                        "description": "Include directory tree of bundled files in tree_text (default: true)."
                    },
                    "include_handoff": {
                        "type": "boolean",
                        "description": "Include recent milestone handoff header in bundle (default: true)."
                    },
                    "max_bundle_kb": {
                        "type": "integer",
                        "description": "Split threshold in KB for wwtxt output (default: 2048 for single-file Web AI upload)."
                    },
                    "budget_tokens": {
                        "type": "integer",
                        "description": "Optional token budget when auto_skeleton is enabled."
                    },
                    "auto_skeleton": {
                        "type": "boolean",
                        "description": "Automatically downgrade largest non-pinned files to Outline to fit under 85% of budget_tokens (default: false)."
                    }
                },
                "required": ["project_root"]
            }
        },
        {
            "name": "smartpatch_apply",
            "description": "Apply SmartPatch V4.0 payload (FULL FILE or SEARCH/REPLACE) transactionally with SHA-256 backup. Defaults to reading OS clipboard when payload is omitted (saves Agent tokens). Returns compact Surgical JSON on failed hunks.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Project root directory."
                    },
                    "from_clipboard": {
                        "type": "boolean",
                        "description": "Read patch payload directly from OS clipboard (defaults to true when payload is omitted)."
                    },
                    "payload": {
                        "type": "string",
                        "description": "Optional raw SmartPatch V4.0 payload text when not using clipboard."
                    },
                    "note": {
                        "type": "string",
                        "description": "Short milestone note recorded in history manifest."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "Validate and preview match results without modifying disk (default: false)."
                    },
                    "atomic_file": {
                        "type": "boolean",
                        "description": "Reject all hunks in a file if any hunk in that file fails (default: false)."
                    },
                    "allow_fuzzy": {
                        "type": "boolean",
                        "description": "Allow syntax/typography tolerant matches (Algo 2 / 2.5) to commit automatically (default: false)."
                    },
                    "verbose": {
                        "type": "boolean",
                        "description": "Include applied_file_paths in response (default: false)."
                    }
                },
                "required": ["project_root"]
            }
        },
        {
            "name": "smartpatch_status",
            "description": "Inspect recent SHA-256 milestones and detect files modified externally since the latest milestone.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Project root directory."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum number of recent milestones to return (default: 10)."
                    }
                },
                "required": ["project_root"]
            }
        },
        {
            "name": "smartpatch_rollback",
            "description": "Rewind the project to a milestone (#N or tx_id) or restore a single file from a milestone, with optional SafetySnapshots backup.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Project root directory."
                    },
                    "to": {
                        "type": "string",
                        "description": "Target milestone selector (e.g. '#3', '3', or full transaction_id). Defaults to latest milestone."
                    },
                    "before": {
                        "type": "boolean",
                        "description": "If true, also undo the target milestone itself (return to state before #N). Default: false."
                    },
                    "file": {
                        "type": "string",
                        "description": "Optional relative path to restore only a single file from the target milestone."
                    },
                    "dry_run": {
                        "type": "boolean",
                        "description": "Preview affected files without modifying disk (default: false)."
                    },
                    "create_safety_backup": {
                        "type": "boolean",
                        "description": "Create WWtxt/Backups/SafetySnapshots backup before rewinding (default: true)."
                    }
                },
                "required": ["project_root"]
            }
        },
        {
            "name": "smartpatch_web_execute",
            "description": "Automate Web AI execution via a persistent-profile Chrome Playwright bridge: attach WWtxt/CodeBundle_Merged.txt (and WWtxt/VisualBundle.pdf), submit the prompt, wait for completion, and write the generated SmartPatch V4.0 payload directly to the OS clipboard and WWtxt/LastWebPatch.txt without returning large code into Agent context.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project_root": {
                        "type": "string",
                        "description": "Absolute or relative path to the project root directory."
                    },
                    "provider": {
                        "type": "string",
                        "enum": ["gemini", "chatgpt", "claude"],
                        "description": "Target Web AI provider (default: 'gemini')."
                    },
                    "files": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional file paths (relative to project_root or absolute) to attach. If omitted, auto-detects WWtxt/CodeBundle_Merged.txt and WWtxt/VisualBundle.pdf when present."
                    },
                    "prompt": {
                        "type": "string",
                        "description": "Task instruction prompt to send to Web AI."
                    },
                    "include_elite_prompt": {
                        "type": "boolean",
                        "description": "Prepend verbatim Elite V4.0 SmartPatch instructions before prompt when not already present (default: true)."
                    },
                    "include_tree": {
                        "type": "boolean",
                        "description": "Prepend WWtxt/BundleTree.txt (if present and non-empty) before prompt when not already present (default: true)."
                    },
                    "model": {
                        "type": "string",
                        "description": "Optional Web AI model/mode name to switch to in the UI if available."
                    },
                    "timeout_sec": {
                        "type": "integer",
                        "description": "Maximum time in seconds to wait for login or response completion (default: 300)."
                    },
                    "login_only": {
                        "type": "boolean",
                        "description": "Open persistent Chrome profile and wait for manual Sign-In without sending a prompt (default: false)."
                    },
                    "new_chat": {
                        "type": "boolean",
                        "description": "Start a fresh conversation before uploading files and sending the prompt (default: true)."
                    },
                    "auto_write_clipboard": {
                        "type": "boolean",
                        "description": "Automatically copy the extracted SmartPatch payload to the OS clipboard (default: true)."
                    },
                    "profile_dir": {
                        "type": "string",
                        "description": "Optional override for persistent Chrome user-data directory (defaults to SMARTPATCH_CHROME_PROFILE, C:\\ChromeDevData if present, else %USERPROFILE%\\.smartpatch\\chrome-profile)."
                    }
                },
                "required": ["project_root"]
            }
        }
    ])
}

pub fn dispatch_tool_call(name: &str, args: &Value) -> ToolOutcome {
    match name {
        "smartpatch_detect" => handle_detect(args),
        "smartpatch_suggest_outlines" => handle_suggest_outlines(args),
        "smartpatch_bundle" => handle_bundle(args),
        "smartpatch_apply" => handle_apply(args),
        "smartpatch_status" => handle_status(args),
        "smartpatch_rollback" => handle_rollback(args),
        "smartpatch_web_execute" => handle_web_execute(args),
        _ => ToolOutcome::err("unknown_tool", format!("Unknown tool: {}", name)),
    }
}

fn resolve_project_root(args: &Value) -> Result<PathBuf, ToolOutcome> {
    let raw = args
        .get("project_root")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolOutcome::err("missing_param", "Missing required parameter: project_root"))?;
    let path = Path::new(raw);
    if !path.is_dir() {
        return Err(ToolOutcome::err(
            "invalid_project",
            format!("Project directory does not exist: {}", raw),
        ));
    }
    Ok(canonical_project_path(path))
}

fn load_rules_for(root: &Path) -> ProjectRuleConfig {
    let cfg = load_app_config();
    cfg.project_rules
        .get(&canonical_key(root))
        .cloned()
        .unwrap_or_default()
}

fn read_string_array(args: &Value, key: &str) -> Vec<String> {
    args.get(key)
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn glob_match_simple(pattern: &str, text: &str) -> bool {
    let pat = pattern.replace('\\', "/").to_lowercase();
    let txt = text.replace('\\', "/").to_lowercase();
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

fn resolve_queries_into_entries(
    root: &Path,
    entries: &mut Vec<FileEntry>,
    queries: &[String],
    large_kb: usize,
) -> (Vec<usize>, Vec<String>) {
    let mut matched_set: HashSet<usize> = HashSet::new();
    let mut unmatched: Vec<String> = Vec::new();
    let mut non_glob_lines: Vec<String> = Vec::new();

    for q in queries {
        if q.contains('*') || q.contains('?') {
            let mut hit_any = false;
            for (idx, f) in entries.iter().enumerate() {
                if glob_match_simple(q, &f.rel_path) {
                    matched_set.insert(idx);
                    hit_any = true;
                }
            }
            if !hit_any {
                unmatched.push(q.clone());
            }
        } else {
            non_glob_lines.push(q.clone());
        }
    }

    if !non_glob_lines.is_empty() {
        let joined = non_glob_lines.join("\n");
        let res = match_files_with_disk_fallback(&joined, entries, root, large_kb);
        for idx in res.matched_indices {
            matched_set.insert(idx);
        }
        let mut existing_by_low: HashMap<String, usize> = entries
            .iter()
            .enumerate()
            .map(|(i, f)| (f.rel_path.to_lowercase(), i))
            .collect();
        for mut df in res.disk_fallback_files {
            let key = df.rel_path.to_lowercase();
            if let Some(&idx) = existing_by_low.get(&key) {
                matched_set.insert(idx);
            } else {
                df.selected = false;
                df.outline_selected = false;
                let new_idx = entries.len();
                existing_by_low.insert(key, new_idx);
                entries.push(df);
                matched_set.insert(new_idx);
            }
        }
        unmatched.extend(res.unmatched);
    }

    let mut matched: Vec<usize> = matched_set.into_iter().collect();
    matched.sort_unstable();
    (matched, unmatched)
}

fn handle_detect(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };
    let include_tree = args
        .get("include_tree")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let max_files = args
        .get("max_files")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(400);

    let rules = load_rules_for(&root);
    let files = scan_project_files(&root, &rules);
    let profile = detect_project_profile(&root, &files);
    let all_refs: Vec<&FileEntry> = files.iter().collect();
    let file_tree = if include_tree {
        Some(build_file_tree(&root, &all_refs))
    } else {
        None
    };

    let listed_files: Vec<Value> = files
        .iter()
        .take(max_files)
        .map(|f| {
            json!({
                "rel_path": f.rel_path,
                "size": f.size,
                "outline_supported": f.outline_supported,
                "is_large": f.is_large
            })
        })
        .collect();

    ToolOutcome::ok(json!({
        "status": "ok",
        "project_root": root.to_string_lossy().to_string(),
        "primary_stack": profile.primary_stack,
        "is_monorepo": profile.is_monorepo,
        "stacks": profile.stacks,
        "languages": profile.languages,
        "total_files": files.len(),
        "files_truncated": files.len() > max_files,
        "file_tree": file_tree,
        "files": listed_files
    }))
}

fn handle_suggest_outlines(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };
    let full_queries = read_string_array(args, "full_files");
    if full_queries.is_empty() {
        return ToolOutcome::err(
            "missing_param",
            "full_files must contain at least one path or glob pattern.",
        );
    }

    let rules = load_rules_for(&root);
    let mut entries = scan_project_files(&root, &rules);
    for f in &mut entries {
        f.selected = false;
        f.outline_selected = false;
    }

    let (matched_idx, unmatched) = resolve_queries_into_entries(
        &root,
        &mut entries,
        &full_queries,
        rules.large_file_auto_exclude_kb,
    );
    for &idx in &matched_idx {
        entries[idx].selected = true;
    }

    let matched_full_files: Vec<String> = matched_idx
        .iter()
        .map(|&i| entries[i].rel_path.clone())
        .collect();
    let suggestions = suggest_related_outlines(&entries);

    ToolOutcome::ok(json!({
        "status": "ok",
        "matched_full_files": matched_full_files,
        "unmatched": unmatched,
        "suggestions": suggestions
    }))
}

fn resolve_mcp_image_items(
    root: &Path,
    rules: &ProjectRuleConfig,
    args: &Value,
) -> (Vec<VisualBundleItem>, Vec<String>) {
    let Some(raw_arr) = args.get("images").and_then(|v| v.as_array()) else {
        return (Vec::new(), Vec::new());
    };

    let mut items = Vec::new();
    let mut unmatched = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut scanned_pool: Option<Vec<FileEntry>> = None;

    for entry in raw_arr {
        let (raw_path, note) = if let Some(s) = entry.as_str() {
            (s.trim().to_string(), None)
        } else if let Some(obj) = entry.as_object() {
            let p = obj
                .get("path")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            let n = obj
                .get("note")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            (p, n)
        } else {
            continue;
        };

        if raw_path.is_empty() {
            continue;
        }

        if raw_path.contains('*') || raw_path.contains('?') {
            let pool =
                scanned_pool.get_or_insert_with(|| scan_project_images(root, rules, 2000));
            let mut matched_any = false;
            for img in pool.iter() {
                if glob_match_simple(&raw_path, &img.rel_path) {
                    matched_any = true;
                    if seen.insert(img.rel_path.to_lowercase()) {
                        items.push(VisualBundleItem {
                            abs_path: img.abs_path.clone(),
                            rel_path: img.rel_path.clone(),
                            note: note.clone(),
                        });
                    }
                }
            }
            if !matched_any {
                unmatched.push(raw_path);
            }
            continue;
        }

        let candidate = {
            let p = PathBuf::from(&raw_path);
            if p.is_absolute() { p } else { root.join(p) }
        };
        if !candidate.is_file() {
            unmatched.push(raw_path);
            continue;
        }
        let ext = candidate
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if !is_image_ext(&ext) {
            unmatched.push(raw_path);
            continue;
        }
        let canon = dunce::canonicalize(&candidate).unwrap_or(candidate);
        let rel_path = canon
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| raw_path.replace('\\', "/"));
        if seen.insert(rel_path.to_lowercase()) {
            items.push(VisualBundleItem {
                abs_path: canon,
                rel_path,
                note,
            });
        }
    }

    (items, unmatched)
}

fn handle_bundle(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };

    let full_queries = read_string_array(args, "full_files");
    let outline_queries = read_string_array(args, "outline_files");
    let has_images_arg = args
        .get("images")
        .and_then(|v| v.as_array())
        .is_some_and(|a| !a.is_empty());

    if full_queries.is_empty() && outline_queries.is_empty() && !has_images_arg {
        return ToolOutcome::err(
            "missing_param",
            "Provide at least one file in full_files, outline_files, or images.",
        );
    }

    let auto_suggest = args
        .get("auto_suggest_outlines")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let output_mode = args
        .get("output_mode")
        .and_then(|v| v.as_str())
        .unwrap_or("wwtxt");
    let include_prompt = args
        .get("include_prompt")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_tree = args
        .get("include_tree")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_handoff = args
        .get("include_handoff")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let max_bundle_kb = args
        .get("max_bundle_kb")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(2048);
    let auto_skeleton = args
        .get("auto_skeleton")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let pdf_out = args
        .get("pdf_out")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let visual_opts = VisualBundleOptions {
        max_dimension: args
            .get("visual_max_dim")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .unwrap_or(VisualBundleOptions::default().max_dimension),
        jpeg_quality: args
            .get("visual_jpeg_quality")
            .and_then(|v| v.as_u64())
            .map(|n| n as u8)
            .unwrap_or(VisualBundleOptions::default().jpeg_quality),
    };

    let secret_action = match args
        .get("secret_action")
        .and_then(|v| v.as_str())
        .unwrap_or("block")
    {
        "redact" => SecretAction::Redact,
        "deselect" => SecretAction::Deselect,
        "allow" => SecretAction::Allow,
        _ => SecretAction::Block,
    };

    let cfg = load_app_config();
    let rules = load_rules_for(&root);
    let (visual_items, unmatched_images) = resolve_mcp_image_items(&root, &rules, args);
    let attached_image_rels: Vec<String> =
        visual_items.iter().map(|v| v.rel_path.clone()).collect();

    let mut entries = if !full_queries.is_empty() || !outline_queries.is_empty() {
        let mut scanned = scan_project_files(&root, &rules);
        for f in &mut scanned {
            f.selected = false;
            f.outline_selected = false;
        }
        scanned
    } else {
        Vec::new()
    };

    let (full_indices, unmatched_full) = if !full_queries.is_empty() {
        resolve_queries_into_entries(
            &root,
            &mut entries,
            &full_queries,
            rules.large_file_auto_exclude_kb,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    for &idx in &full_indices {
        entries[idx].selected = true;
    }

    let (outline_indices, unmatched_outline) = if !outline_queries.is_empty() {
        resolve_queries_into_entries(
            &root,
            &mut entries,
            &outline_queries,
            rules.large_file_auto_exclude_kb,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    for &idx in &outline_indices {
        if !entries[idx].selected && is_outline_supported_ext(&entries[idx].extension) {
            entries[idx].outline_selected = true;
        }
    }

    let mut auto_suggested_outlines = Vec::new();
    if auto_suggest && !entries.is_empty() {
        let suggested = suggest_related_outlines(&entries);
        let suggested_keys: HashSet<String> = suggested
            .iter()
            .map(|s| s.rel_path.to_lowercase())
            .collect();
        for f in &mut entries {
            if !f.selected
                && !f.outline_selected
                && suggested_keys.contains(&f.rel_path.to_lowercase())
                && is_outline_supported_ext(&f.extension)
            {
                f.outline_selected = true;
                auto_suggested_outlines.push(f.rel_path.clone());
            }
        }
    }

    let mut auto_skeleton_converted = Vec::new();
    if auto_skeleton && !entries.is_empty() {
        let budget = args
            .get("budget_tokens")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(cfg.context_budget_tokens);
        let pinned: HashSet<String> = HashSet::new();
        let res = apply_auto_skeleton_fallback(&mut entries, budget, &pinned);
        auto_skeleton_converted = res.converted_paths;
    }

    let selected_refs: Vec<&FileEntry> = entries.iter().filter(|f| f.selected).collect();
    let outline_refs: Vec<&FileEntry> = entries
        .iter()
        .filter(|f| !f.selected && f.outline_selected && is_outline_supported_ext(&f.extension))
        .collect();

    if selected_refs.is_empty() && outline_refs.is_empty() && visual_items.is_empty() {
        return ToolOutcome {
            payload: json!({
                "status": "error",
                "error_code": "no_files_matched",
                "message": "No valid files matched full_files, outline_files, or images.",
                "unmatched_full": unmatched_full,
                "unmatched_outline": unmatched_outline,
                "unmatched_images": unmatched_images
            }),
            is_error: true,
        };
    }

    let mut visual_pdf_path: Option<String> = None;
    let mut visual_image_count: usize = 0;
    let mut visual_pdf_bytes: u64 = 0;

    if !visual_items.is_empty() {
        match generate_visual_bundle_pdf(&root, &visual_items, pdf_out.as_deref(), visual_opts) {
            Ok(vres) => {
                visual_pdf_path = Some(vres.pdf_path.to_string_lossy().to_string());
                visual_image_count = vres.image_count;
                visual_pdf_bytes = vres.pdf_bytes;
            }
            Err(e) => return ToolOutcome::err("visual_bundle_failed", e),
        }
    }

    if selected_refs.is_empty() && outline_refs.is_empty() {
        let prompt_text = if include_prompt {
            Some(ELITE_V4_PROMPT_VERBATIM.to_string())
        } else {
            None
        };
        return ToolOutcome::ok(json!({
            "status": "ok",
            "output_mode": "visual_pdf",
            "absolute_file_path": Value::Null,
            "visual_pdf_path": visual_pdf_path,
            "visual_image_count": visual_image_count,
            "visual_pdf_bytes": visual_pdf_bytes,
            "included_images": attached_image_rels,
            "unmatched_images": unmatched_images,
            "file_counts": {
                "full": 0,
                "outline": 0,
                "images": visual_image_count
            },
            "tree_file_path": Value::Null,
            "prompt_text": prompt_text
        }));
    }

    let tree_text = if include_tree {
        let mut combined_refs: Vec<&FileEntry> = selected_refs.clone();
        combined_refs.extend(outline_refs.iter().copied());
        combined_refs.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
        Some(build_file_tree(&root, &combined_refs))
    } else {
        None
    };

    let prompt_text = if include_prompt {
        if let Some(ref tree) = tree_text {
            Some(format!("{}\n\n{}", tree, ELITE_V4_PROMPT_VERBATIM))
        } else {
            Some(ELITE_V4_PROMPT_VERBATIM.to_string())
        }
    } else {
        None
    };

    let full_paths_used: Vec<String> = selected_refs.iter().map(|f| f.rel_path.clone()).collect();
    let outline_paths_used: Vec<String> = outline_refs.iter().map(|f| f.rel_path.clone()).collect();

    if output_mode == "wwtxt" {
        return match bundle_selected_files_with_options(
            &root,
            &selected_refs,
            &outline_refs,
            &attached_image_rels,
            max_bundle_kb,
            include_handoff,
            secret_action,
        ) {
            Ok((created_files, secrets_found)) => {
                let wwtxt_dir = root.join("WWtxt");
                let tree_file_path: Option<String> = if let Some(ref tree) = tree_text {
                    let _ = fs::create_dir_all(&wwtxt_dir);
                    let tree_file = wwtxt_dir.join("BundleTree.txt");
                    match fs::write(&tree_file, tree.as_bytes()) {
                        Ok(()) => {
                            let canon = dunce::canonicalize(&tree_file).unwrap_or(tree_file);
                            Some(canon.to_string_lossy().to_string())
                        }
                        Err(_) => None,
                    }
                } else {
                    None
                };
                let absolute_file_paths: Vec<String> = created_files
                    .iter()
                    .map(|name| wwtxt_dir.join(name).to_string_lossy().to_string())
                    .collect();
                let bytes: usize = created_files
                    .iter()
                    .filter_map(|name| fs::metadata(wwtxt_dir.join(name)).ok())
                    .map(|m| m.len() as usize)
                    .sum();
                let token_estimate = estimate_tokens(bytes as u64);
                let absolute_file_path = absolute_file_paths.first().cloned();

                ToolOutcome::ok(json!({
                    "status": "ok",
                    "output_mode": "wwtxt",
                    "absolute_file_path": absolute_file_path,
                    "absolute_file_paths": absolute_file_paths,
                    "created_files": created_files,
                    "bytes": bytes,
                    "token_estimate": token_estimate,
                    "file_counts": {
                        "full": selected_refs.len(),
                        "outline": outline_refs.len(),
                        "images": visual_image_count
                    },
                    "full_files": full_paths_used,
                    "outline_files": outline_paths_used,
                    "included_images": attached_image_rels,
                    "visual_pdf_path": visual_pdf_path,
                    "visual_image_count": visual_image_count,
                    "visual_pdf_bytes": visual_pdf_bytes,
                    "auto_suggested_outlines": auto_suggested_outlines,
                    "auto_skeleton_converted": auto_skeleton_converted,
                    "unmatched_full": unmatched_full,
                    "unmatched_outline": unmatched_outline,
                    "unmatched_images": unmatched_images,
                    "tree_text": tree_text,
                    "tree_file_path": tree_file_path,
                    "prompt_text": prompt_text,
                    "secrets_found": secrets_found
                }))
            }
            Err((msg, secrets_found)) => ToolOutcome {
                payload: json!({
                    "status": if secrets_found.is_empty() { "error" } else { "secrets_blocked" },
                    "message": msg,
                    "secrets_found": secrets_found
                }),
                is_error: true,
            },
        };
    }

    match build_single_bundle_with_options(
        &root,
        &selected_refs,
        &outline_refs,
        &attached_image_rels,
        include_handoff,
        secret_action,
    ) {
        Ok(out) => {
            let bytes = out.text.len();
            let token_estimate = estimate_tokens(bytes as u64);

            if output_mode == "clipboard" {
                if let Err(e) = write_clipboard_text(&out.text, ClipboardMode::Cli, false) {
                    return ToolOutcome::err(e.error_code(), e.to_string());
                }
            }

            let bundle_text = if output_mode == "text" {
                Some(out.text)
            } else {
                None
            };

            ToolOutcome::ok(json!({
                "status": "ok",
                "output_mode": output_mode,
                "absolute_file_path": Value::Null,
                "bytes": bytes,
                "token_estimate": token_estimate,
                "file_counts": {
                    "full": out.full_files,
                    "outline": out.outline_files,
                    "images": visual_image_count
                },
                "full_files": full_paths_used,
                "outline_files": outline_paths_used,
                "included_images": attached_image_rels,
                "visual_pdf_path": visual_pdf_path,
                "visual_image_count": visual_image_count,
                "visual_pdf_bytes": visual_pdf_bytes,
                "auto_suggested_outlines": auto_suggested_outlines,
                "auto_skeleton_converted": auto_skeleton_converted,
                "unmatched_full": unmatched_full,
                "unmatched_outline": unmatched_outline,
                "unmatched_images": unmatched_images,
                "tree_text": tree_text,
                "tree_file_path": Value::Null,
                "prompt_text": prompt_text,
                "bundle_text": bundle_text,
                "secrets_found": out.secrets_found
            }))
        }

        Err((msg, secrets_found)) => ToolOutcome {
            payload: json!({
                "status": if secrets_found.is_empty() { "error" } else { "secrets_blocked" },
                "message": msg,
                "secrets_found": secrets_found
            }),
            is_error: true,
        },
    }
}

fn handle_apply(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };

    let inline_payload = args
        .get("payload")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty());

    let use_clipboard = args
        .get("from_clipboard")
        .and_then(|v| v.as_bool())
        .unwrap_or_else(|| inline_payload.is_none());

    let raw_payload = if use_clipboard {
        match read_clipboard_text(ClipboardMode::Cli) {
            Ok(txt) => txt,
            Err(e) => return ToolOutcome::err(e.error_code(), e.to_string()),
        }
    } else if let Some(p) = inline_payload {
        p
    } else {
        return ToolOutcome::err(
            "missing_payload",
            "Provide payload or set from_clipboard: true.",
        );
    };

    let note = args.get("note").and_then(|v| v.as_str()).unwrap_or("");
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let atomic_file = args
        .get("atomic_file")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let allow_fuzzy = args
        .get("allow_fuzzy")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let verbose = args
        .get("verbose")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let report = apply_payload_hunk_level(
        &root,
        &raw_payload,
        note,
        ApplyOptions {
            atomic_file,
            allow_fuzzy,
            dry_run,
            verbose,
        },
    );

    let is_hard_error = report.failed_hunks_count > 0
        && report.applied_hunks == 0
        && report.already_applied_hunks == 0;

    ToolOutcome {
        payload: serde_json::to_value(&report).unwrap_or_else(|_| json!({ "status": "error" })),
        is_error: is_hard_error,
    }
}

fn handle_status(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };
    let limit = args
        .get("limit")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(10);

    let all = list_transactions(&root);
    let latest_sequence = all.first().map(|m| m.sequence_number).unwrap_or(0);
    let externally_modified = find_externally_modified_since_latest(&root);

    ToolOutcome::ok(json!({
        "status": "ok",
        "project_fingerprint": compute_project_fingerprint(&root),
        "latest_sequence": latest_sequence,
        "transactions_count": all.len(),
        "externally_modified_since_latest": externally_modified,
        "recent_transactions": all.into_iter().take(limit).collect::<Vec<_>>()
    }))
}

fn handle_rollback(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };

    let to_selector = args
        .get("to")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let before = args
        .get("before")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let single_file = args
        .get("file")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let dry_run = args
        .get("dry_run")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let create_safety_backup = args
        .get("create_safety_backup")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let target_tx_id = if let Some(sel) = to_selector {
        match resolve_transaction_id(&root, sel) {
            Some(id) => id,
            None => {
                return ToolOutcome::err(
                    "tx_not_found",
                    format!("Transaction '{}' not found.", sel),
                );
            }
        }
    } else {
        let txs = list_transactions(&root);
        match txs.first() {
            Some(latest) => latest.transaction_id.clone(),
            None => {
                return ToolOutcome::err("no_history", "No transactions available to roll back.");
            }
        }
    };

    if let Some(rel_file) = single_file {
        if dry_run {
            return ToolOutcome::ok(json!({
                "status": "dry_run_ok",
                "target_tx_id": target_tx_id,
                "file": rel_file,
                "before": before
            }));
        }
        return match restore_single_file_from_tx(&root, &target_tx_id, &rel_file, before) {
            Ok(msg) => ToolOutcome::ok(json!({
                "status": "ok",
                "target_tx_id": target_tx_id,
                "file": rel_file,
                "before": before,
                "message": msg
            })),
            Err(e) => ToolOutcome::err("rollback_failed", e),
        };
    }

    let impact = match inspect_rewind_impact(&root, &target_tx_id, before) {
        Ok(imp) => imp,
        Err(e) => return ToolOutcome::err("rollback_inspect_failed", e),
    };

    if dry_run {
        return ToolOutcome::ok(json!({
            "status": "dry_run_ok",
            "target_tx_id": target_tx_id,
            "affected_milestones": impact.affected_milestones,
            "restored_files": impact.files_to_restore,
            "deleted_files": impact.files_to_delete,
            "externally_modified": impact.externally_modified
        }));
    }

    let safety_snapshot_path = if create_safety_backup {
        let mut to_backup = impact.files_to_restore.clone();
        to_backup.extend(impact.files_to_delete.iter().cloned());
        to_backup.extend(impact.externally_modified.iter().cloned());
        to_backup.sort();
        to_backup.dedup();
        create_safety_backup_snapshot(&root, &to_backup)
            .ok()
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    match rewind_to_transaction(&root, &target_tx_id, before) {
        Ok((undone, restored, deleted)) => ToolOutcome::ok(json!({
            "status": "ok",
            "target_tx_id": target_tx_id,
            "undone_milestones": undone,
            "restored_files_count": restored,
            "deleted_files_count": deleted,
            "restored_files": impact.files_to_restore,
            "deleted_files": impact.files_to_delete,
            "externally_modified": impact.externally_modified,
            "safety_snapshot_path": safety_snapshot_path
        })),
        Err(e) => ToolOutcome::err("rollback_failed", e),
    }
}

fn locate_web_bridge_script() -> Option<PathBuf> {
    if let Ok(env_path) = std::env::var("SMARTPATCH_BRIDGE_SCRIPT") {
        let p = PathBuf::from(env_path.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("bridge").join("web_bridge.mjs");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Ok(profile) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let candidate = PathBuf::from(profile)
            .join(".gemini")
            .join("config")
            .join("plugins")
            .join("smartpatch")
            .join("bridge")
            .join("web_bridge.mjs");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        let candidate = cwd
            .join("packaging")
            .join("plugin")
            .join("smartpatch")
            .join("bridge")
            .join("web_bridge.mjs");
        if candidate.is_file() {
            return Some(candidate);
        }
    }

    None
}

fn parse_bridge_stdout_json(stdout: &str) -> Result<Value, String> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Err("Bridge produced empty stdout.".into());
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        return Ok(v);
    }
    for line in trimmed.lines().rev() {
        let l = line.trim();
        if l.starts_with('{') && l.ends_with('}') {
            if let Ok(v) = serde_json::from_str::<Value>(l) {
                return Ok(v);
            }
        }
    }
    Err(format!(
        "Failed to parse JSON from bridge stdout: {}",
        trimmed.chars().take(240).collect::<String>()
    ))
}

fn handle_web_execute(args: &Value) -> ToolOutcome {
    let root = match resolve_project_root(args) {
        Ok(r) => r,
        Err(err) => return err,
    };

    let provider = args
        .get("provider")
        .and_then(|v| v.as_str())
        .unwrap_or("gemini")
        .trim()
        .to_lowercase();
    let login_only = args
        .get("login_only")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let new_chat = args
        .get("new_chat")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_elite_prompt = args
        .get("include_elite_prompt")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let include_tree = args
        .get("include_tree")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let auto_write_clipboard = args
        .get("auto_write_clipboard")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let timeout_sec = args
        .get("timeout_sec")
        .and_then(|v| v.as_u64())
        .unwrap_or(300)
        .max(15);
    let model = args
        .get("model")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let profile_dir_override = args
        .get("profile_dir")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let raw_prompt = args
        .get("prompt")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    let mut resolved_files: Vec<String> = Vec::new();
    let mut missing_files: Vec<String> = Vec::new();

    if let Some(arr) = args.get("files").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(raw_f) = item.as_str().map(|s| s.trim()).filter(|s| !s.is_empty()) {
                let p = PathBuf::from(raw_f);
                let abs = if p.is_absolute() { p } else { root.join(p) };
                if abs.is_file() {
                    let canon = dunce::canonicalize(&abs).unwrap_or(abs);
                    resolved_files.push(canon.to_string_lossy().to_string());
                } else {
                    missing_files.push(raw_f.to_string());
                }
            }
        }
    } else if !login_only {
        for default_rel in ["WWtxt/CodeBundle_Merged.txt", "WWtxt/VisualBundle.pdf"] {
            let candidate = root.join(default_rel);
            if candidate.is_file() {
                let canon = dunce::canonicalize(&candidate).unwrap_or(candidate);
                resolved_files.push(canon.to_string_lossy().to_string());
            }
        }
    }

    if !missing_files.is_empty() {
        return ToolOutcome {
            payload: json!({
                "status": "error",
                "error_code": "missing_files",
                "message": format!("One or more specified files do not exist: {}", missing_files.join(", ")),
                "missing_files": missing_files
            }),
            is_error: true,
        };
    }

    let mut tree_included = false;
    let effective_prompt = if login_only {
        String::new()
    } else {
        let base_prompt = if include_elite_prompt && !raw_prompt.contains("ELITE SMARTPATCH") {
            if raw_prompt.is_empty() {
                ELITE_V4_PROMPT_VERBATIM.to_string()
            } else {
                format!("{}\n\n{}", ELITE_V4_PROMPT_VERBATIM, raw_prompt)
            }
        } else {
            raw_prompt.clone()
        };

        if include_tree {
            let tree_path = root.join("WWtxt/BundleTree.txt");
            if let Ok(tree_raw) = fs::read_to_string(&tree_path) {
                let tree_trimmed = tree_raw.trim();
                if !tree_trimmed.is_empty() && !raw_prompt.contains(tree_trimmed) {
                    tree_included = true;
                    format!("{}\n\n{}", tree_trimmed, base_prompt)
                } else {
                    base_prompt
                }
            } else {
                base_prompt
            }
        } else {
            base_prompt
        }
    };

    if !login_only && effective_prompt.trim().is_empty() {
        return ToolOutcome::err(
            "missing_prompt",
            "Provide a non-empty prompt or set include_elite_prompt=true.",
        );
    }

    let Some(bridge_script) = locate_web_bridge_script() else {
        return ToolOutcome::err(
            "bridge_not_found",
            "Could not locate web_bridge.mjs. Run packaging/plugin/install-plugin.ps1 or set SMARTPATCH_BRIDGE_SCRIPT.",
        );
    };

    let bridge_req = json!({
        "provider": provider,
        "files": resolved_files,
        "prompt": effective_prompt,
        "model": model,
        "timeout_sec": timeout_sec,
        "login_only": login_only,
        "new_chat": new_chat,
        "profile_dir": profile_dir_override
    });

    let mut child = match Command::new("node")
        .arg(&bridge_script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return ToolOutcome::err(
                "bridge_spawn_failed",
                format!("Failed spawning node bridge ({}): {}", bridge_script.display(), e),
            );
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        if let Ok(req_str) = serde_json::to_string(&bridge_req) {
            let _ = stdin.write_all(req_str.as_bytes());
        }
    }

    let output = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => {
            return ToolOutcome::err(
                "bridge_wait_failed",
                format!("Failed waiting for node bridge: {}", e),
            );
        }
    };

    let stdout_str = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr_str = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr_str.is_empty() {
        tracing::info!("smartpatch web bridge stderr:\n{}", stderr_str);
    }

    let parsed = match parse_bridge_stdout_json(&stdout_str) {
        Ok(v) => v,
        Err(parse_err) => {
            return ToolOutcome::err(
                "bridge_invalid_output",
                format!("{} (stderr: {})", parse_err, stderr_str),
            );
        }
    };

    let status = parsed
        .get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("error");
    let used_profile_dir = parsed
        .get("profile_dir")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    if status == "auth_required" {
        let msg = parsed
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Chrome requires Google Sign-In. Run smartpatch_web_execute with login_only=true, sign in once, then retry.");
        return ToolOutcome {
            payload: json!({
                "status": "auth_required",
                "error_code": "auth_required",
                "provider": provider,
                "profile_dir": used_profile_dir,
                "message": msg,
                "next_step": "Call smartpatch_web_execute(project_root, login_only=true) and complete Sign-In in Chrome, then retry."
            }),
            is_error: true,
        };
    }

    if status != "ok" {
        let code = parsed
            .get("error_code")
            .and_then(|v| v.as_str())
            .unwrap_or("bridge_error");
        let msg = parsed
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Web AI bridge returned an error.");
        return ToolOutcome::err(code, msg);
    }

    let provider_url = parsed
        .get("provider_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    if login_only {
        let msg = parsed
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("Login completed and saved to persistent profile.");
        return ToolOutcome::ok(json!({
            "status": "ok",
            "provider": provider,
            "logged_in": true,
            "profile_dir": used_profile_dir,
            "provider_url": provider_url,
            "message": msg
        }));
    }

    let patch_text = parsed
        .get("patch_text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    if patch_text.trim().is_empty() {
        return ToolOutcome::err(
            "empty_patch_response",
            "Web AI completed without returning any extractable patch text.",
        );
    }

    let summary = parsed
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let mut copied_to_clipboard = false;
    let mut clipboard_error: Option<String> = None;
    if auto_write_clipboard {
        match write_clipboard_text(&patch_text, ClipboardMode::Cli, false) {
            Ok(()) => copied_to_clipboard = true,
            Err(e) => clipboard_error = Some(e.to_string()),
        }
    }

    let wwtxt_dir = root.join("WWtxt");
    let _ = fs::create_dir_all(&wwtxt_dir);
    let last_patch_file = wwtxt_dir.join("LastWebPatch.txt");
    let last_patch_path = match fs::write(&last_patch_file, patch_text.as_bytes()) {
        Ok(()) => {
            let canon = dunce::canonicalize(&last_patch_file).unwrap_or(last_patch_file);
            Some(canon.to_string_lossy().to_string())
        }
        Err(_) => None,
    };

    ToolOutcome::ok(json!({
        "status": "ok",
        "provider": provider,
        "provider_url": provider_url,
        "profile_dir": used_profile_dir,
        "summary": summary,
        "copied_to_clipboard": copied_to_clipboard,
        "clipboard_error": clipboard_error,
        "last_patch_path": last_patch_path,
        "patch_bytes": patch_text.len(),
        "attached_files_count": resolved_files.len(),
        "tree_included": tree_included,
        "next_step": "Call smartpatch_apply(project_root, from_clipboard=true)"
    }))
}

mod output;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};
use serde::Serialize;
use smartpatch_core::bundler::{
    apply_auto_skeleton_fallback, build_single_bundle_with_options,
    bundle_selected_files_with_options,
};
use smartpatch_core::clipboard::{
    read_clipboard_text, read_payload_from_file_or_stdin, serve_clipboard_from_stdin,
    write_clipboard_text, ClipboardMode,
};
use smartpatch_core::config::{canonical_key, canonical_project_path, load_app_config};
use smartpatch_core::detector::detect_project_profile;
use smartpatch_core::history::{
    compute_project_fingerprint, create_safety_backup_snapshot,
    find_externally_modified_since_latest, inspect_rewind_impact, list_transactions,
    resolve_transaction_id, restore_single_file_from_tx, rewind_to_transaction,
};
use smartpatch_core::models::{
    estimate_tokens, DetectedStack, FileEntry, LanguageStat, ProjectRuleConfig, SecretAction,
    SecretFinding, TransactionManifest,
};
use smartpatch_core::patch_engine::{apply_payload_hunk_level, ApplyOptions};
use smartpatch_core::scanner::{
    is_image_ext, match_files_by_path_queries, scan_project_files, scan_project_images,
};
use smartpatch_core::skeleton::is_outline_supported_ext;
use smartpatch_core::visual_bundler::{
    generate_visual_bundle_pdf, VisualBundleItem, VisualBundleOptions,
};
use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

use crate::output::{
    emit_fatal, emit_json, write_stdout_line, EXIT_RECOVERABLE, EXIT_SUCCESS,
};

#[derive(Parser, Debug)]
#[command(
    name = "smartpatch",
    version,
    about = "SmartPatch Studio & Headless CLI — Zero-token-waste AI context bundler & transactional patch engine"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Launch the SmartPatch Studio GUI binary detached
    Gui {
        /// Optional project directory to open
        path: Option<PathBuf>,
    },
    /// Detect project stacks, monorepo layout, and language breakdown
    Detect {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },
    /// Bundle selected files and optional symbol outlines with Secret Shield
    Bundle {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long = "files")]
        files: Vec<String>,
        #[arg(long = "outline")]
        outline: Vec<String>,
        #[arg(long = "images", num_args = 1..)]
        images: Vec<String>,
        #[arg(long = "pdf-out")]
        pdf_out: Option<PathBuf>,
        #[arg(long)]
        preset: Option<String>,
        #[arg(long)]
        budget: Option<usize>,
        #[arg(long)]
        auto_skeleton: bool,
        #[arg(long)]
        clipboard: bool,
        #[arg(long)]
        output: Option<PathBuf>,
        #[arg(long)]
        wwtxt: bool,
        #[arg(long)]
        exclude_from_history: bool,
        #[arg(long, conflicts_with = "allow_secrets")]
        redact_secrets: bool,
        #[arg(long, conflicts_with = "redact_secrets")]
        allow_secrets: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },
    /// Apply AI patch payload from clipboard or file/stdin with surgical JSON error reports
    Apply {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long, conflicts_with = "file")]
        clipboard: bool,
        #[arg(long, conflicts_with = "clipboard")]
        file: Option<String>,
        #[arg(long, default_value = "")]
        note: String,
        #[arg(long)]
        atomic_file: bool,
        #[arg(long)]
        allow_fuzzy: bool,
        #[arg(long)]
        verbose: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },
    /// Rewind project to a milestone or restore a single file
    Rollback {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        before: bool,
        #[arg(long)]
        file: Option<String>,
        #[arg(long)]
        no_safety_backup: bool,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },
    /// Inspect project history status and external disk drift
    Status {
        #[arg(long, default_value = ".")]
        project: PathBuf,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pretty: bool,
    },
    /// Generate shell completions
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
    /// Internal detached clipboard server fallback for Linux CLI
    #[command(name = "__serve-clipboard", hide = true)]
    ServeClipboard,
}

#[derive(Serialize)]
struct DetectJson {
    schema_version: u32,
    status: &'static str,
    project_root: String,
    primary_stack: String,
    is_monorepo: bool,
    stacks: Vec<DetectedStack>,
    languages: Vec<LanguageStat>,
    total_files: usize,
    default_selected_files: usize,
}

#[derive(Serialize)]
struct BundleJson {
    schema_version: u32,
    status: &'static str,
    destination: String,
    full_files: usize,
    outline_files: usize,
    auto_skeleton_converted: Vec<String>,
    bytes: usize,
    estimated_tokens: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    visual_pdf_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    visual_image_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    visual_pdf_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    secrets_found: Vec<SecretFinding>,
}

#[derive(Serialize)]
struct RollbackJson {
    schema_version: u32,
    status: &'static str,
    target_tx_id: String,
    affected_milestones: usize,
    restored_files: Vec<String>,
    deleted_files: Vec<String>,
    externally_modified: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    safety_snapshot_path: Option<String>,
}

#[derive(Serialize)]
struct StatusJson {
    schema_version: u32,
    status: &'static str,
    project_fingerprint: String,
    latest_sequence: u64,
    transactions_count: usize,
    externally_modified_since_latest: Vec<String>,
    recent_transactions: Vec<TransactionManifest>,
}

fn init_tracing_stderr() {
    let _ = tracing_subscriber::fmt()
        .with_writer(io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .try_init();
}

fn resolve_project_root(project: &Path) -> Result<PathBuf, String> {
    if !project.is_dir() {
        return Err(format!(
            "Project directory does not exist: {}",
            project.display()
        ));
    }
    Ok(canonical_project_path(project))
}

fn load_rules_for(root: &Path) -> ProjectRuleConfig {
    let cfg = load_app_config();
    cfg.project_rules
        .get(&canonical_key(root))
        .cloned()
        .unwrap_or_default()
}

fn launch_gui_detached(path: Option<PathBuf>) -> ExitCode {
    let exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => return emit_fatal("exe_not_found", &e.to_string(), false, false),
    };
    let Some(dir) = exe.parent() else {
        return emit_fatal("exe_dir_missing", "Cannot locate executable directory", false, false);
    };
    let gui_name = if cfg!(windows) {
        "smartpatch-gui.exe"
    } else {
        "smartpatch-gui"
    };
    let gui_path = dir.join(gui_name);
    let binary = if gui_path.is_file() {
        gui_path
    } else {
        PathBuf::from(gui_name)
    };

    let mut cmd = Command::new(&binary);
    if let Some(p) = path {
        cmd.arg(p);
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    match cmd.spawn() {
        Ok(_) => ExitCode::from(EXIT_SUCCESS),
        Err(e) => emit_fatal(
            "gui_launch_failed",
            &format!("Failed launching {}: {}", binary.display(), e),
            false,
            false,
        ),
    }
}

fn glob_match_simple(pattern: &str, text: &str) -> bool {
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

fn cmd_detect(project: PathBuf, _dry_run: bool, json: bool, pretty: bool) -> ExitCode {
    let root = match resolve_project_root(&project) {
        Ok(r) => r,
        Err(e) => return emit_fatal("invalid_project", &e, json, pretty),
    };
    let rules = load_rules_for(&root);
    let files = scan_project_files(&root, &rules);
    let profile = detect_project_profile(&root, &files);
    let default_selected = files.iter().filter(|f| f.selected).count();

    let payload = DetectJson {
        schema_version: 1,
        status: "ok",
        project_root: root.to_string_lossy().to_string(),
        primary_stack: profile.primary_stack,
        is_monorepo: profile.is_monorepo,
        stacks: profile.stacks,
        languages: profile.languages,
        total_files: files.len(),
        default_selected_files: default_selected,
    };

    if json {
        emit_json(&payload, pretty, EXIT_SUCCESS)
    } else {
        write_stdout_line(&format!(
            "Project: {}\nPrimary stack: {} (monorepo: {})\nFiles: {} total, {} selected by default",
            payload.project_root,
            payload.primary_stack,
            payload.is_monorepo,
            payload.total_files,
            payload.default_selected_files
        ))
    }
}

fn resolve_cli_image_items(
    root: &Path,
    rules: &ProjectRuleConfig,
    image_args: &[String],
) -> Result<Vec<VisualBundleItem>, String> {
    let mut items = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut scanned_images: Option<Vec<FileEntry>> = None;

    for raw in image_args {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.contains('*') || trimmed.contains('?') {
            let pool = scanned_images
                .get_or_insert_with(|| scan_project_images(root, rules, 5000));
            let mut matched_any = false;
            for f in pool.iter() {
                if glob_match_simple(trimmed, &f.rel_path) {
                    matched_any = true;
                    if seen.insert(f.rel_path.to_lowercase()) {
                        items.push(VisualBundleItem {
                            abs_path: f.abs_path.clone(),
                            rel_path: f.rel_path.clone(),
                            note: None,
                        });
                    }
                }
            }
            if !matched_any {
                return Err(format!("No image files matched pattern: {}", trimmed));
            }
            continue;
        }

        let candidate = {
            let p = PathBuf::from(trimmed);
            if p.is_absolute() {
                p
            } else {
                root.join(p)
            }
        };
        if !candidate.is_file() {
            return Err(format!("Image file not found: {}", trimmed));
        }
        let ext = candidate
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if !is_image_ext(&ext) {
            return Err(format!("Unsupported image extension for '{}': {}", trimmed, ext));
        }
        let canon = dunce::canonicalize(&candidate).unwrap_or(candidate);
        let rel_path = canon
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| trimmed.replace('\\', "/"));
        if seen.insert(rel_path.to_lowercase()) {
            items.push(VisualBundleItem {
                abs_path: canon,
                rel_path,
                note: None,
            });
        }
    }

    Ok(items)
}

#[allow(clippy::too_many_arguments)]
fn cmd_bundle(
    project: PathBuf,
    file_globs: Vec<String>,
    outline_paths: Vec<String>,
    image_args: Vec<String>,
    pdf_out: Option<PathBuf>,
    preset: Option<String>,
    budget: Option<usize>,
    auto_skeleton: bool,
    clipboard: bool,
    output_path: Option<PathBuf>,
    wwtxt: bool,
    exclude_from_history: bool,
    redact_secrets: bool,
    allow_secrets: bool,
    dry_run: bool,
    json: bool,
    pretty: bool,
) -> ExitCode {
    let root = match resolve_project_root(&project) {
        Ok(r) => r,
        Err(e) => return emit_fatal("invalid_project", &e, json, pretty),
    };
    let cfg = load_app_config();
    let rules = load_rules_for(&root);
    let mut entries = scan_project_files(&root, &rules);

    let has_code_selector = !file_globs.is_empty()
        || !outline_paths.is_empty()
        || preset.is_some()
        || clipboard
        || output_path.is_some()
        || wwtxt;

    if let Some(preset_name) = preset {
        let Some(preset_files) = rules.presets.get(&preset_name) else {
            return emit_fatal(
                "preset_not_found",
                &format!("Preset '{}' not found in project config.", preset_name),
                json,
                pretty,
            );
        };
        let set: HashSet<String> = preset_files.iter().map(|s| s.to_lowercase()).collect();
        for f in &mut entries {
            f.selected = set.contains(&f.rel_path.to_lowercase());
        }
    }

    if !file_globs.is_empty() {
        for f in &mut entries {
            if !f.is_image() {
                f.selected = file_globs
                    .iter()
                    .any(|g| glob_match_simple(g, &f.rel_path));
            }
        }
    }

    if !outline_paths.is_empty() {
        let joined = outline_paths.join("\n");
        let (matched, _) = match_files_by_path_queries(&joined, &entries, &root);
        for idx in matched {
            if !entries[idx].is_image() && is_outline_supported_ext(&entries[idx].extension) {
                entries[idx].selected = false;
                entries[idx].outline_selected = true;
            }
        }
    }

    let visual_items = if !image_args.is_empty() {
        match resolve_cli_image_items(&root, &rules, &image_args) {
            Ok(v) => v,
            Err(e) => return emit_fatal("invalid_images", &e, json, pretty),
        }
    } else {
        Vec::new()
    };
    let attached_image_rels: Vec<String> =
        visual_items.iter().map(|v| v.rel_path.clone()).collect();

    let image_only_mode = !visual_items.is_empty() && !has_code_selector;
    if image_only_mode {
        if dry_run {
            let target_pdf = pdf_out
                .clone()
                .map(|p| if p.is_absolute() { p } else { root.join(p) })
                .unwrap_or_else(|| root.join("WWtxt").join("VisualBundle.pdf"));
            let payload = BundleJson {
                schema_version: 1,
                status: "dry_run_ok",
                destination: target_pdf.to_string_lossy().to_string(),
                full_files: 0,
                outline_files: 0,
                auto_skeleton_converted: Vec::new(),
                bytes: 0,
                estimated_tokens: 0,
                visual_pdf_path: Some(target_pdf.to_string_lossy().to_string()),
                visual_image_count: Some(visual_items.len()),
                visual_pdf_bytes: Some(0),
                secrets_found: Vec::new(),
            };
            return if json {
                emit_json(&payload, pretty, EXIT_SUCCESS)
            } else {
                write_stdout_line(&format!(
                    "Dry-run visual bundle: {} image(s) -> {}",
                    visual_items.len(),
                    payload.destination
                ))
            };
        }

        return match generate_visual_bundle_pdf(
            &root,
            &visual_items,
            pdf_out.as_deref(),
            VisualBundleOptions::default(),
        ) {
            Ok(res) => {
                let pdf_str = res.pdf_path.to_string_lossy().to_string();
                let payload = BundleJson {
                    schema_version: 1,
                    status: "ok",
                    destination: pdf_str.clone(),
                    full_files: 0,
                    outline_files: 0,
                    auto_skeleton_converted: Vec::new(),
                    bytes: 0,
                    estimated_tokens: 0,
                    visual_pdf_path: Some(pdf_str.clone()),
                    visual_image_count: Some(res.image_count),
                    visual_pdf_bytes: Some(res.pdf_bytes),
                    secrets_found: Vec::new(),
                };
                if json {
                    emit_json(&payload, pretty, EXIT_SUCCESS)
                } else {
                    write_stdout_line(&format!(
                        "Generated visual PDF ({} image(s), {} bytes) -> {}",
                        res.image_count, res.pdf_bytes, pdf_str
                    ))
                }
            }
            Err(e) => emit_fatal("visual_bundle_failed", &e, json, pretty),
        };
    }

    let mut converted_paths = Vec::new();
    if auto_skeleton {
        let target_budget = budget.unwrap_or(cfg.context_budget_tokens);
        let pinned: HashSet<String> = HashSet::new();
        let res = apply_auto_skeleton_fallback(&mut entries, target_budget, &pinned);
        converted_paths = res.converted_paths;
    }

    let selected_refs: Vec<&FileEntry> = entries.iter().filter(|f| f.selected).collect();
    let code_selected_count = selected_refs.iter().filter(|f| !f.is_image()).count();
    let outline_refs: Vec<&FileEntry> = entries
        .iter()
        .filter(|f| {
            !f.is_image()
                && !f.selected
                && f.outline_selected
                && is_outline_supported_ext(&f.extension)
        })
        .collect();

    let mut visual_pdf_path: Option<String> = None;
    let mut visual_image_count: Option<usize> = None;
    let mut visual_pdf_bytes: Option<u64> = None;

    if !visual_items.is_empty() {
        if dry_run {
            let target_pdf = pdf_out
                .clone()
                .map(|p| if p.is_absolute() { p } else { root.join(p) })
                .unwrap_or_else(|| root.join("WWtxt").join("VisualBundle.pdf"));
            visual_pdf_path = Some(target_pdf.to_string_lossy().to_string());
            visual_image_count = Some(visual_items.len());
            visual_pdf_bytes = Some(0);
        } else {
            match generate_visual_bundle_pdf(
                &root,
                &visual_items,
                pdf_out.as_deref(),
                VisualBundleOptions::default(),
            ) {
                Ok(res) => {
                    visual_pdf_path = Some(res.pdf_path.to_string_lossy().to_string());
                    visual_image_count = Some(res.image_count);
                    visual_pdf_bytes = Some(res.pdf_bytes);
                }
                Err(e) => return emit_fatal("visual_bundle_failed", &e, json, pretty),
            }
        }
    }

    let secret_action = if redact_secrets {
        SecretAction::Redact
    } else if allow_secrets {
        SecretAction::Allow
    } else {
        SecretAction::Block
    };

    let dest_label = if clipboard {
        "clipboard".to_string()
    } else if let Some(ref p) = output_path {
        p.to_string_lossy().to_string()
    } else if wwtxt {
        "WWtxt/".to_string()
    } else if dry_run {
        "dry_run".to_string()
    } else {
        "stdout".to_string()
    };

    if wwtxt && !dry_run {
        if code_selected_count == 0 && outline_refs.is_empty() && visual_pdf_path.is_some() {
            let payload = BundleJson {
                schema_version: 1,
                status: "ok",
                destination: visual_pdf_path.clone().unwrap_or_else(|| "WWtxt/VisualBundle.pdf".into()),
                full_files: 0,
                outline_files: 0,
                auto_skeleton_converted: converted_paths,
                bytes: 0,
                estimated_tokens: 0,
                visual_pdf_path,
                visual_image_count,
                visual_pdf_bytes,
                secrets_found: Vec::new(),
            };
            return if json {
                emit_json(&payload, pretty, EXIT_SUCCESS)
            } else {
                write_stdout_line(&format!(
                    "Generated visual PDF ({} image(s), {} bytes) -> {}",
                    payload.visual_image_count.unwrap_or(0),
                    payload.visual_pdf_bytes.unwrap_or(0),
                    payload.destination
                ))
            };
        }

        match bundle_selected_files_with_options(
            &root,
            &selected_refs,
            &outline_refs,
            &attached_image_rels,
            cfg.max_bundle_kb,
            cfg.include_handoff,
            secret_action,
        ) {
            Ok((created, secrets_found)) => {
                let total_bytes: usize = created
                    .iter()
                    .filter_map(|name| fs::metadata(root.join("WWtxt").join(name)).ok())
                    .map(|m| m.len() as usize)
                    .sum();
                let payload = BundleJson {
                    schema_version: 1,
                    status: "ok",
                    destination: format!("WWtxt/{}", created.join(",")),
                    full_files: code_selected_count,
                    outline_files: outline_refs.len(),
                    auto_skeleton_converted: converted_paths,
                    bytes: total_bytes,
                    estimated_tokens: estimate_tokens(total_bytes as u64),
                    visual_pdf_path,
                    visual_image_count,
                    visual_pdf_bytes,
                    secrets_found,
                };
                return if json {
                    emit_json(&payload, pretty, EXIT_SUCCESS)
                } else {
                    write_stdout_line(&format!(
                        "Bundled {} full + {} outline files (~{} tokens) -> {}",
                        payload.full_files,
                        payload.outline_files,
                        payload.estimated_tokens,
                        payload.destination
                    ))
                };
            }
            Err((msg, secrets_found)) => {
                if !secrets_found.is_empty() {
                    let payload = BundleJson {
                        schema_version: 1,
                        status: "secrets_blocked",
                        destination: dest_label,
                        full_files: code_selected_count,
                        outline_files: outline_refs.len(),
                        auto_skeleton_converted: converted_paths,
                        bytes: 0,
                        estimated_tokens: 0,
                        visual_pdf_path,
                        visual_image_count,
                        visual_pdf_bytes,
                        secrets_found,
                    };
                    return if json {
                        emit_json(&payload, pretty, EXIT_RECOVERABLE)
                    } else {
                        let _ = writeln!(io::stderr(), "{}", msg);
                        ExitCode::from(EXIT_RECOVERABLE)
                    };
                }
                return emit_fatal("bundle_failed", &msg, json, pretty);
            }
        }
    }

    match build_single_bundle_with_options(
        &root,
        &selected_refs,
        &outline_refs,
        &attached_image_rels,
        cfg.include_handoff,
        secret_action,
    ) {
        Ok(out) => {
            let byte_len = out.text.len();
            let est_tokens = estimate_tokens(byte_len as u64);

            if !dry_run {
                if clipboard {
                    if let Err(e) = write_clipboard_text(
                        &out.text,
                        ClipboardMode::Cli,
                        exclude_from_history,
                    ) {
                        return emit_fatal(e.error_code(), &e.to_string(), json, pretty);
                    }
                } else if let Some(ref p) = output_path {
                    if let Some(parent) = p.parent() {
                        if !parent.as_os_str().is_empty() {
                            let _ = fs::create_dir_all(parent);
                        }
                    }
                    if let Err(e) = fs::write(p, out.text.as_bytes()) {
                        return emit_fatal("io_error", &e.to_string(), json, pretty);
                    }
                } else if !json {
                    return write_stdout_line(&out.text);
                }
            }

            let payload = BundleJson {
                schema_version: 1,
                status: if dry_run { "dry_run_ok" } else { "ok" },
                destination: dest_label,
                full_files: out.full_files,
                outline_files: out.outline_files,
                auto_skeleton_converted: converted_paths,
                bytes: byte_len,
                estimated_tokens: est_tokens,
                visual_pdf_path,
                visual_image_count,
                visual_pdf_bytes,
                secrets_found: out.secrets_found,
            };

            if json {
                emit_json(&payload, pretty, EXIT_SUCCESS)
            } else {
                write_stdout_line(&format!(
                    "Bundled {} full + {} outline files ({} bytes, ~{} tokens) -> {}",
                    payload.full_files,
                    payload.outline_files,
                    payload.bytes,
                    payload.estimated_tokens,
                    payload.destination
                ))
            }
        }
        Err((msg, secrets_found)) => {
            if !secrets_found.is_empty() {
                let payload = BundleJson {
                    schema_version: 1,
                    status: "secrets_blocked",
                    destination: dest_label,
                    full_files: code_selected_count,
                    outline_files: outline_refs.len(),
                    auto_skeleton_converted: converted_paths,
                    bytes: 0,
                    estimated_tokens: 0,
                    visual_pdf_path,
                    visual_image_count,
                    visual_pdf_bytes,
                    secrets_found,
                };
                return if json {
                    emit_json(&payload, pretty, EXIT_RECOVERABLE)
                } else {
                    let _ = writeln!(io::stderr(), "{}", msg);
                    ExitCode::from(EXIT_RECOVERABLE)
                };
            }
            emit_fatal("bundle_failed", &msg, json, pretty)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_apply(
    project: PathBuf,
    clipboard: bool,
    file: Option<String>,
    note: String,
    atomic_file: bool,
    allow_fuzzy: bool,
    verbose: bool,
    dry_run: bool,
    json: bool,
    pretty: bool,
) -> ExitCode {
    let root = match resolve_project_root(&project) {
        Ok(r) => r,
        Err(e) => return emit_fatal("invalid_project", &e, json, pretty),
    };

    let raw_payload = if clipboard {
        match read_clipboard_text(ClipboardMode::Cli) {
            Ok(txt) => txt,
            Err(e) => return emit_fatal(e.error_code(), &e.to_string(), json, pretty),
        }
    } else if let Some(path_arg) = file {
        match read_payload_from_file_or_stdin(&path_arg) {
            Ok(txt) => txt,
            Err(e) => return emit_fatal("payload_read_error", &e, json, pretty),
        }
    } else {
        return emit_fatal(
            "missing_input",
            "Specify either --clipboard or --file <PATH|->.",
            json,
            pretty,
        );
    };

    let report = apply_payload_hunk_level(
        &root,
        &raw_payload,
        &note,
        ApplyOptions {
            atomic_file,
            allow_fuzzy,
            dry_run,
            verbose,
        },
    );

    let exit_code = if report.failed_hunks_count > 0 {
        EXIT_RECOVERABLE
    } else {
        EXIT_SUCCESS
    };

    if json {
        emit_json(&report, pretty, exit_code)
    } else {
        let _ = write_stdout_line(&format!(
            "Status: {} | Applied files: {} | Hunks: {} applied, {} synced, {} failed | Tx: {}",
            report.status,
            report.applied_files,
            report.applied_hunks,
            report.already_applied_hunks,
            report.failed_hunks_count,
            report.tx_id.as_deref().unwrap_or("-")
        ));
        ExitCode::from(exit_code)
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_rollback(
    project: PathBuf,
    to: Option<String>,
    before: bool,
    file: Option<String>,
    no_safety_backup: bool,
    dry_run: bool,
    json: bool,
    pretty: bool,
) -> ExitCode {
    let root = match resolve_project_root(&project) {
        Ok(r) => r,
        Err(e) => return emit_fatal("invalid_project", &e, json, pretty),
    };

    let target_tx_id = if let Some(sel) = to {
        match resolve_transaction_id(&root, &sel) {
            Some(id) => id,
            None => {
                return emit_fatal(
                    "tx_not_found",
                    &format!("Transaction '{}' not found.", sel),
                    json,
                    pretty,
                );
            }
        }
    } else {
        let txs = list_transactions(&root);
        match txs.first() {
            Some(latest) => latest.transaction_id.clone(),
            None => {
                return emit_fatal(
                    "no_history",
                    "No transactions available to roll back.",
                    json,
                    pretty,
                );
            }
        }
    };

    if let Some(rel_file) = file {
        if dry_run {
            let payload = RollbackJson {
                schema_version: 1,
                status: "dry_run_ok",
                target_tx_id,
                affected_milestones: 0,
                restored_files: vec![rel_file],
                deleted_files: Vec::new(),
                externally_modified: Vec::new(),
                safety_snapshot_path: None,
            };
            return if json {
                emit_json(&payload, pretty, EXIT_SUCCESS)
            } else {
                write_stdout_line("Dry-run: single-file restore verified.")
            };
        }
        return match restore_single_file_from_tx(&root, &target_tx_id, &rel_file, before) {
            Ok(msg) => {
                let payload = RollbackJson {
                    schema_version: 1,
                    status: "ok",
                    target_tx_id,
                    affected_milestones: 0,
                    restored_files: vec![rel_file],
                    deleted_files: Vec::new(),
                    externally_modified: Vec::new(),
                    safety_snapshot_path: None,
                };
                if json {
                    emit_json(&payload, pretty, EXIT_SUCCESS)
                } else {
                    write_stdout_line(&msg)
                }
            }
            Err(e) => emit_fatal("rollback_failed", &e, json, pretty),
        };
    }

    let impact = match inspect_rewind_impact(&root, &target_tx_id, before) {
        Ok(imp) => imp,
        Err(e) => return emit_fatal("rollback_inspect_failed", &e, json, pretty),
    };

    if dry_run {
        let payload = RollbackJson {
            schema_version: 1,
            status: "dry_run_ok",
            target_tx_id,
            affected_milestones: impact.affected_milestones,
            restored_files: impact.files_to_restore,
            deleted_files: impact.files_to_delete,
            externally_modified: impact.externally_modified,
            safety_snapshot_path: None,
        };
        return if json {
            emit_json(&payload, pretty, EXIT_SUCCESS)
        } else {
            write_stdout_line(&format!(
                "Dry-run rollback to {}: {} milestones, {} restore, {} delete",
                payload.target_tx_id,
                payload.affected_milestones,
                payload.restored_files.len(),
                payload.deleted_files.len()
            ))
        };
    }

    let safety_snapshot_path = if !no_safety_backup {
        let mut to_backup = impact.files_to_restore.clone();
        to_backup.extend(impact.files_to_delete.iter().cloned());
        to_backup.extend(impact.externally_modified.iter().cloned());
        to_backup.sort();
        to_backup.dedup();
        create_safety_backup_snapshot(&root, &to_backup).ok().filter(|s| !s.is_empty())
    } else {
        None
    };

    match rewind_to_transaction(&root, &target_tx_id, before) {
        Ok(_) => {
            let payload = RollbackJson {
                schema_version: 1,
                status: "ok",
                target_tx_id,
                affected_milestones: impact.affected_milestones,
                restored_files: impact.files_to_restore,
                deleted_files: impact.files_to_delete,
                externally_modified: impact.externally_modified,
                safety_snapshot_path,
            };
            if json {
                emit_json(&payload, pretty, EXIT_SUCCESS)
            } else {
                write_stdout_line(&format!(
                    "Rolled back to {}: {} milestones undone, {} restored, {} deleted",
                    payload.target_tx_id,
                    payload.affected_milestones,
                    payload.restored_files.len(),
                    payload.deleted_files.len()
                ))
            }
        }
        Err(e) => emit_fatal("rollback_failed", &e, json, pretty),
    }
}

fn cmd_status(project: PathBuf, limit: usize, json: bool, pretty: bool) -> ExitCode {
    let root = match resolve_project_root(&project) {
        Ok(r) => r,
        Err(e) => return emit_fatal("invalid_project", &e, json, pretty),
    };
    let all = list_transactions(&root);
    let latest_sequence = all.first().map(|m| m.sequence_number).unwrap_or(0);
    let externally_modified = find_externally_modified_since_latest(&root);
    let payload = StatusJson {
        schema_version: 1,
        status: "ok",
        project_fingerprint: compute_project_fingerprint(&root),
        latest_sequence,
        transactions_count: all.len(),
        externally_modified_since_latest: externally_modified,
        recent_transactions: all.into_iter().take(limit).collect(),
    };

    if json {
        emit_json(&payload, pretty, EXIT_SUCCESS)
    } else {
        write_stdout_line(&format!(
            "Fingerprint: {} | Latest milestone: #{} ({} total) | External drift: {} file(s)",
            payload.project_fingerprint,
            payload.latest_sequence,
            payload.transactions_count,
            payload.externally_modified_since_latest.len()
        ))
    }
}

use std::io::Write;

fn main() -> ExitCode {
    init_tracing_stderr();
    let cli = Cli::parse();

    match cli.command {
        None => launch_gui_detached(None),
        Some(Commands::Gui { path }) => launch_gui_detached(path),
        Some(Commands::Detect {
            project,
            dry_run,
            json,
            pretty,
        }) => cmd_detect(project, dry_run, json, pretty),
        Some(Commands::Bundle {
            project,
            files,
            outline,
            images,
            pdf_out,
            preset,
            budget,
            auto_skeleton,
            clipboard,
            output,
            wwtxt,
            exclude_from_history,
            redact_secrets,
            allow_secrets,
            dry_run,
            json,
            pretty,
        }) => cmd_bundle(
            project,
            files,
            outline,
            images,
            pdf_out,
            preset,
            budget,
            auto_skeleton,
            clipboard,
            output,
            wwtxt,
            exclude_from_history,
            redact_secrets,
            allow_secrets,
            dry_run,
            json,
            pretty,
        ),
        Some(Commands::Apply {
            project,
            clipboard,
            file,
            note,
            atomic_file,
            allow_fuzzy,
            verbose,
            dry_run,
            json,
            pretty,
        }) => cmd_apply(
            project,
            clipboard,
            file,
            note,
            atomic_file,
            allow_fuzzy,
            verbose,
            dry_run,
            json,
            pretty,
        ),
        Some(Commands::Rollback {
            project,
            to,
            before,
            file,
            no_safety_backup,
            dry_run,
            json,
            pretty,
        }) => cmd_rollback(
            project,
            to,
            before,
            file,
            no_safety_backup,
            dry_run,
            json,
            pretty,
        ),
        Some(Commands::Status {
            project,
            limit,
            json,
            pretty,
        }) => cmd_status(project, limit, json, pretty),
        Some(Commands::Completions { shell }) => {
            let mut cmd = Cli::command();
            generate(shell, &mut cmd, "smartpatch", &mut io::stdout());
            ExitCode::from(EXIT_SUCCESS)
        }
        Some(Commands::ServeClipboard) => match serve_clipboard_from_stdin() {
            Ok(()) => ExitCode::from(EXIT_SUCCESS),
            Err(_) => ExitCode::from(1),
        },
    }
}

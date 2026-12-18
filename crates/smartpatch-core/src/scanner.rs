use ignore::{overrides::OverrideBuilder, WalkBuilder, WalkState};
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::models::{FileEntry, ProjectRuleConfig};
use crate::skeleton::is_outline_supported_ext;

pub const DEFAULT_EXCLUDED_DIRS: &[&str] = &[
    "node_modules",
    "dist",
    "dist-electron",
    "release",
    "out",
    "build",
    ".git",
    ".vscode",
    ".idea",
    "WWtxt",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    "coverage",
    ".vite",
    ".webpack",
    ".electron-vite",
    "storybook-static",
    "playwright-report",
    "test-results",
    ".parcel-cache",
    ".svelte-kit",
    "__pycache__",
    ".venv",
    "venv",
    "env",
    "bin",
    "obj",
    ".vs",
    "target",
    "site-packages",
    ".gradle",
    ".dart_tool",
];

pub const DEFAULT_EXCLUDED_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
    "Cargo.lock",
    "poetry.lock",
    "uv.lock",
    "go.sum",
    "pubspec.lock",
    "Gemfile.lock",
    "composer.lock",
    ".DS_Store",
    "Thumbs.db",
    "*.min.js",
    "*.min.css",
    "*.map",
    "*.tsbuildinfo",
];

pub const SUPPORTED_EXTS: &[&str] = &[
    ".rs", ".toml", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
    ".css", ".scss", ".sass", ".less", ".html", ".vue", ".svelte", ".json",
    ".yaml", ".yml", ".py", ".pyw", ".cs", ".xaml", ".csproj", ".sln",
    ".sql", ".prisma", ".graphql", ".proto", ".sh", ".ps1", ".bat", ".cmd", ".vbs",
    ".md", ".mdx", ".cfg", ".ini", ".xml", ".go", ".java", ".kt", ".kts",
    ".c", ".cpp", ".h", ".hpp", ".php", ".rb", ".swift", ".dart", ".cmake",
    ".log", ".txt", ".csv", ".tsv", ".conf", ".properties", ".dockerfile", ".gitignore",
    ".gradle", ".mod",
];

pub const IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp"];

pub fn is_image_ext(ext: &str) -> bool {
    let low = ext.trim().to_lowercase();
    IMAGE_EXTS.contains(&low.as_str())
}

pub const SUPPORTED_SPECIAL_FILES: &[&str] = &[
    "dockerfile",
    "makefile",
    ".gitignore",
    ".env.example",
    ".env.sample",
    ".env.template",
    ".env.schema",
    ".nvmrc",
    ".npmrc",
    ".prettierrc",
    ".eslintrc",
    ".editorconfig",
    "procfile",
];

pub fn is_safe_template_filename(filename: &str) -> bool {
    let low = filename.to_lowercase();
    matches!(
        low.as_str(),
        ".env.example" | ".env.sample" | ".env.template" | ".env.schema"
    ) || low.ends_with(".example.json")
}

pub fn is_sensitive_filename(filename: &str) -> bool {
    let low = filename.to_lowercase();
    if is_safe_template_filename(&low) {
        return false;
    }
    if low == ".env" || low.starts_with(".env.") {
        return true;
    }
    if matches!(
        low.as_str(),
        "id_rsa"
            | "id_ed25519"
            | "id_ecdsa"
            | "secrets.json"
            | "secrets.yaml"
            | "secrets.yml"
            | ".pypirc"
            | ".netrc"
    ) {
        return true;
    }
    if low.ends_with(".pem")
        || low.ends_with(".key")
        || low.ends_with(".p12")
        || low.ends_with(".pfx")
        || low.ends_with(".jks")
        || low.ends_with(".keystore")
        || low.ends_with(".ppk")
        || low.ends_with(".tfstate")
        || low.ends_with(".tfvars")
    {
        return true;
    }
    if low.ends_with(".json")
        && (low.contains("credentials")
            || low.contains("service-account")
            || low.contains("service_account"))
    {
        return true;
    }
    false
}

fn is_ignored_file_pattern(filename: &str) -> bool {
    let low = filename.to_lowercase();
    low.ends_with(".min.js")
        || low.ends_with(".min.css")
        || low.ends_with(".map")
        || low.ends_with(".tsbuildinfo")
}

pub fn is_likely_binary_file(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 8192];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    if n == 0 {
        return false;
    }
    let slice = &buf[..n];
    if slice.contains(&0) {
        return true;
    }
    let ctrl_count = slice
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x0C | 0x1B))
        .count();
    (ctrl_count as f64 / n as f64) > 0.15
}

pub fn normalize_folder_rule(raw: &str, project_root: &Path) -> String {
    let mut val = raw
        .trim()
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']' | ',' | ';' | ' '))
        .replace('\\', "/");
    let root_norm = project_root
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_string();
    if val
        .to_lowercase()
        .starts_with(&(root_norm.to_lowercase() + "/"))
    {
        val = val[root_norm.len() + 1..].to_string();
    }
    val.trim_start_matches("./").trim_matches('/').to_string()
}

pub fn matches_folder_rules(rel_path: &str, rules: &[String]) -> bool {
    if rules.is_empty() {
        return false;
    }
    let rel_norm = rel_path.replace('\\', "/");
    let dir_part = match rel_norm.rsplit_once('/') {
        Some((d, _)) => d.to_lowercase(),
        None => return false,
    };
    let segments: Vec<&str> = dir_part.split('/').filter(|s| !s.is_empty()).collect();
    let padded = format!("/{}/", dir_part);

    for r in rules {
        let pat = r.trim().replace('\\', "/").trim_matches('/').to_lowercase();
        if pat.is_empty() {
            continue;
        }
        if pat.contains('/') {
            if dir_part == pat
                || dir_part.starts_with(&(pat.clone() + "/"))
                || padded.contains(&format!("/{}/", pat))
            {
                return true;
            }
        } else if segments.iter().any(|seg| *seg == pat) {
            return true;
        }
    }
    false
}

fn build_walker(project_root: &Path, respect_gitignore: bool) -> WalkBuilder {
    let mut ov = OverrideBuilder::new(project_root);
    for dir in DEFAULT_EXCLUDED_DIRS {
        let _ = ov.add(&format!("!{}/**", dir));
        let _ = ov.add(&format!("!**/{}/**", dir));
    }
    let _ = ov.add("!Backup_*/**");
    let _ = ov.add("!**/Backup_*/**");
    let _ = ov.add("!vendor/bundle/**");
    for glob in DEFAULT_EXCLUDED_FILES {
        let _ = ov.add(&format!("!{}", glob));
    }

    let mut wb = WalkBuilder::new(project_root);
    wb.hidden(false)
        .require_git(false)
        .parents(true)
        .git_ignore(respect_gitignore)
        .git_exclude(respect_gitignore)
        .git_global(respect_gitignore)
        .follow_links(false);

    if let Ok(overrides) = ov.build() {
        wb.overrides(overrides);
    }
    wb
}

pub fn list_non_ignored_dirs(project_root: &Path, respect_gitignore: bool) -> Vec<PathBuf> {
    let wb = build_walker(project_root, respect_gitignore);
    let dirs_acc: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
    wb.build_parallel().run(|| {
        let dirs_ref = &dirs_acc;
        let mut local = Vec::new();
        Box::new(move |res| {
            if let Ok(entry) = res {
                if entry.file_type().is_some_and(|ft| ft.is_dir()) {
                    local.push(entry.into_path());
                }
            }
            if local.len() >= 64 {
                if let Ok(mut guard) = dirs_ref.lock() {
                    guard.append(&mut local);
                }
            }
            WalkState::Continue
        })
    });
    let mut all = dirs_acc.into_inner().unwrap_or_default();
    if all.is_empty() && project_root.is_dir() {
        all.push(project_root.to_path_buf());
    }
    all.sort();
    all.dedup();
    all
}

pub fn scan_project_files(project_root: &Path, rules: &ProjectRuleConfig) -> Vec<FileEntry> {
    scan_project_files_preserving(project_root, rules, None, None)
}

pub fn scan_project_files_preserving(
    project_root: &Path,
    rules: &ProjectRuleConfig,
    prev_selection: Option<&HashMap<String, bool>>,
    prev_outline_selection: Option<&HashMap<String, bool>>,
) -> Vec<FileEntry> {
    let special_files: HashSet<&str> = SUPPORTED_SPECIAL_FILES.iter().copied().collect();
    let mut supported: HashSet<String> = SUPPORTED_EXTS.iter().map(|s| (*s).to_string()).collect();
    for extra in &rules.extra_extensions {
        let clean = extra.trim().to_lowercase();
        if !clean.is_empty() {
            if clean.starts_with('.') {
                supported.insert(clean);
            } else {
                supported.insert(format!(".{}", clean));
            }
        }
    }

    let disabled_exts: HashSet<String> = rules
        .disabled_extensions
        .iter()
        .map(|e| e.to_lowercase())
        .collect();

    let large_threshold_bytes: u64 = (rules.large_file_auto_exclude_kb as u64) * 1024;
    let wb = build_walker(project_root, rules.respect_gitignore);
    let collected: Mutex<Vec<FileEntry>> = Mutex::new(Vec::new());

    wb.build_parallel().run(|| {
        let collected_ref = &collected;
        let special_ref = &special_files;
        let supported_ref = &supported;
        let disabled_ref = &disabled_exts;
        let excluded_folders = &rules.excluded_folders;
        Box::new(move |res| {
            let Ok(entry) = res else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return WalkState::Continue;
            }
            let abs_path = entry.path().to_path_buf();
            let filename = entry.file_name().to_string_lossy().to_string();
            if is_ignored_file_pattern(&filename) || is_sensitive_filename(&filename) {
                return WalkState::Continue;
            }

            let filename_low = filename.to_lowercase();
            let is_special = special_ref.contains(filename_low.as_str());
            let ext = if is_special {
                Path::new(&filename)
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_else(|| "(cfg)".to_string())
            } else {
                let e = Path::new(&filename)
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                    .unwrap_or_default();
                if !supported_ref.contains(&e) {
                    return WalkState::Continue;
                }
                e
            };

            if is_likely_binary_file(&abs_path) {
                return WalkState::Continue;
            }

            let rel_path = abs_path
                .strip_prefix(project_root)
                .unwrap_or(&abs_path)
                .to_string_lossy()
                .replace('\\', "/");

            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let is_large = large_threshold_bytes > 0 && size > large_threshold_bytes;
            let excluded_folder = matches_folder_rules(&rel_path, excluded_folders);
            let excluded_ext = disabled_ref.contains(&ext);
            let outline_supported = is_outline_supported_ext(&ext);

            let default_selected = !(excluded_folder || excluded_ext || is_large);
            let selected = prev_selection
                .and_then(|map| map.get(&rel_path.to_lowercase()).copied())
                .unwrap_or(default_selected);
            let outline_selected = prev_outline_selection
                .and_then(|map| map.get(&rel_path.to_lowercase()).copied())
                .unwrap_or(false)
                && outline_supported;

            let fe = FileEntry {
                abs_path,
                rel_path,
                filename,
                extension: ext,
                size,
                selected,
                outline_selected,
                is_large,
                outline_supported,
            };
            if let Ok(mut guard) = collected_ref.lock() {
                guard.push(fe);
            }
            WalkState::Continue
        })
    });

    let mut entries = collected.into_inner().unwrap_or_default();
    entries.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
    entries
}

pub fn scan_images_in_dir(
    project_root: &Path,
    target_dir: &Path,
    rules: &ProjectRuleConfig,
    max_results: usize,
) -> (Vec<FileEntry>, bool) {
    let wb = build_walker(target_dir, rules.respect_gitignore);
    let mut entries = Vec::new();
    let mut truncated = false;
    let limit = if max_results == 0 {
        usize::MAX
    } else {
        max_results
    };

    for res in wb.build() {
        let Ok(entry) = res else {
            continue;
        };
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let abs_path = entry.path().to_path_buf();
        let filename = entry.file_name().to_string_lossy().to_string();
        let ext = Path::new(&filename)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if !is_image_ext(&ext) {
            continue;
        }

        let rel_path = abs_path
            .strip_prefix(project_root)
            .or_else(|_| abs_path.strip_prefix(target_dir))
            .unwrap_or(&abs_path)
            .to_string_lossy()
            .replace('\\', "/");
        if matches_folder_rules(&rel_path, &rules.excluded_folders) {
            continue;
        }

        if entries.len() >= limit {
            truncated = true;
            break;
        }

        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        entries.push(FileEntry {
            abs_path,
            rel_path,
            filename,
            extension: ext,
            size,
            selected: false,
            outline_selected: false,
            is_large: false,
            outline_supported: false,
        });
    }

    entries.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
    (entries, truncated)
}

pub fn scan_project_images(
    project_root: &Path,
    rules: &ProjectRuleConfig,
    max_results: usize,
) -> Vec<FileEntry> {
    scan_images_in_dir(project_root, project_root, rules, max_results).0
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImageFolderSummary {
    pub dir_path: String,
    pub direct_image_count: usize,
    pub direct_bytes: u64,
    pub extension_counts: BTreeMap<String, usize>,
}

pub fn scan_image_folder_summaries(
    project_root: &Path,
    rules: &ProjectRuleConfig,
) -> Vec<ImageFolderSummary> {
    let wb = build_walker(project_root, rules.respect_gitignore);
    let acc: Mutex<HashMap<String, (usize, u64, BTreeMap<String, usize>)>> =
        Mutex::new(HashMap::new());

    wb.build_parallel().run(|| {
        let acc_ref = &acc;
        let excluded_folders = &rules.excluded_folders;
        Box::new(move |res| {
            let Ok(entry) = res else {
                return WalkState::Continue;
            };
            if !entry.file_type().is_some_and(|ft| ft.is_file()) {
                return WalkState::Continue;
            }
            let filename = entry.file_name().to_string_lossy();
            let ext = Path::new(filename.as_ref())
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            if !is_image_ext(&ext) {
                return WalkState::Continue;
            }

            let abs_path = entry.path();
            let rel_path = abs_path
                .strip_prefix(project_root)
                .unwrap_or(abs_path)
                .to_string_lossy()
                .replace('\\', "/");
            if matches_folder_rules(&rel_path, excluded_folders) {
                return WalkState::Continue;
            }

            let dir_path = match rel_path.rsplit_once('/') {
                Some((d, _)) => d.to_string(),
                None => String::new(),
            };
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);

            if let Ok(mut guard) = acc_ref.lock() {
                let slot = guard
                    .entry(dir_path)
                    .or_insert_with(|| (0, 0, BTreeMap::new()));
                slot.0 += 1;
                slot.1 += size;
                *slot.2.entry(ext).or_insert(0) += 1;
            }
            WalkState::Continue
        })
    });

    let map = acc.into_inner().unwrap_or_default();
    let mut out: Vec<ImageFolderSummary> = map
        .into_iter()
        .map(|(dir_path, (count, bytes, ext_counts))| ImageFolderSummary {
            dir_path,
            direct_image_count: count,
            direct_bytes: bytes,
            extension_counts: ext_counts,
        })
        .collect();
    out.sort_by(|a, b| a.dir_path.to_lowercase().cmp(&b.dir_path.to_lowercase()));
    out
}

pub fn list_images_in_dir_direct(
    project_root: &Path,
    rel_dir: &str,
    max_results: usize,
) -> (Vec<FileEntry>, bool) {
    let clean = rel_dir.trim().replace('\\', "/").trim_matches('/').to_string();
    let mut target_dir = project_root.to_path_buf();
    if !clean.is_empty() {
        for comp in Path::new(&clean).components() {
            match comp {
                Component::Normal(seg) => target_dir.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return (Vec::new(), false);
                }
            }
        }
    }
    if !target_dir.is_dir() {
        return (Vec::new(), false);
    }

    let Ok(rd) = fs::read_dir(&target_dir) else {
        return (Vec::new(), false);
    };

    let mut entries = Vec::new();
    for item in rd.flatten() {
        let Ok(ft) = item.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let abs_path = item.path();
        let filename = item.file_name().to_string_lossy().to_string();
        let ext = Path::new(&filename)
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        if !is_image_ext(&ext) {
            continue;
        }
        let rel_path = if clean.is_empty() {
            filename.clone()
        } else {
            format!("{}/{}", clean, filename)
        };
        let size = item.metadata().map(|m| m.len()).unwrap_or(0);
        entries.push(FileEntry {
            abs_path,
            rel_path,
            filename,
            extension: ext,
            size,
            selected: false,
            outline_selected: false,
            is_large: false,
            outline_supported: false,
        });
    }

    entries.sort_by(|a, b| a.filename.to_lowercase().cmp(&b.filename.to_lowercase()));
    let limit = if max_results == 0 {
        usize::MAX
    } else {
        max_results
    };
    let truncated = entries.len() > limit;
    if truncated {
        entries.truncate(limit);
    }
    (entries, truncated)
}

fn clean_path_query_line(raw: &str, project_root: &Path) -> String {
    static TAG_RE: OnceLock<Regex> = OnceLock::new();
    static LEAD_RE: OnceLock<Regex> = OnceLock::new();
    static NUM_RE: OnceLock<Regex> = OnceLock::new();
    static SIZE_RE: OnceLock<Regex> = OnceLock::new();

    let tag_re = TAG_RE.get_or_init(|| {
        Regex::new(concat!(
            "@@WW",
            "_FILE_(?:START|END|PATCH):\\s*([^\\n@`]+?)@@"
        ))
        .unwrap()
    });
    let lead_re = LEAD_RE.get_or_init(|| Regex::new(r"^[│├└─\s•*+\->]+").unwrap());
    let num_re = NUM_RE.get_or_init(|| Regex::new(r"^\d+[\.\)]\s+").unwrap());
    let size_re =
        SIZE_RE.get_or_init(|| Regex::new(r"\s+\(\d+(?:\.\d+)?\s*(?:B|KB|MB)\)\s*$").unwrap());

    let mut line = raw.trim().to_string();
    if line.is_empty() {
        return String::new();
    }
    if let Some(caps) = tag_re.captures(&line) {
        line = caps[1].trim().to_string();
    }
    line = lead_re.replace(&line, "").to_string();
    line = num_re.replace(&line, "").to_string();
    line = size_re.replace(&line, "").to_string();
    line = line
        .trim_matches(|c| matches!(c, '`' | '"' | '\'' | '[' | ']' | ',' | ';' | ' '))
        .replace('\\', "/");

    let root_low = project_root
        .to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase();
    if !root_low.is_empty() && line.to_lowercase().starts_with(&(root_low.clone() + "/")) {
        line = line[root_low.len() + 1..].to_string();
    }
    if line.starts_with('/') && Path::new(&line).is_file() {
        return line.trim_end_matches('/').to_string();
    }
    line.trim_start_matches("./").trim_matches('/').to_string()
}

pub fn match_files_by_path_queries(
    raw_input: &str,
    files: &[FileEntry],
    project_root: &Path,
) -> (Vec<usize>, Vec<String>) {
    let mut matched_set: HashSet<usize> = HashSet::new();
    let mut unmatched = Vec::new();

    for raw_ln in raw_input.lines() {
        let q = clean_path_query_line(raw_ln, project_root);
        if q.is_empty() {
            continue;
        }
        let q_low = q.to_lowercase();

        let mut hits: Vec<usize> = files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.rel_path.to_lowercase() == q_low)
            .map(|(i, _)| i)
            .collect();

        if hits.is_empty() {
            let suffix = format!("/{}", q_low);
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.rel_path.to_lowercase().ends_with(&suffix))
                .map(|(i, _)| i)
                .collect();
        }

        if hits.is_empty() && !q_low.contains('/') {
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.filename.to_lowercase() == q_low)
                .map(|(i, _)| i)
                .collect();
            if hits.is_empty() && !q_low.contains('.') {
                hits = files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        Path::new(&f.filename)
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_lowercase() == q_low)
                            .unwrap_or(false)
                    })
                    .map(|(i, _)| i)
                    .collect();
            }
        }

        if hits.is_empty() && q_low.len() >= 3 {
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.rel_path.to_lowercase().contains(&q_low))
                .map(|(i, _)| i)
                .collect();
        }

        if hits.is_empty() {
            unmatched.push(q);
        } else {
            for idx in hits {
                matched_set.insert(idx);
            }
        }
    }

    let mut matched: Vec<usize> = matched_set.into_iter().collect();
    matched.sort_unstable();
    (matched, unmatched)
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct PathQueryMatchResult {
    pub matched_indices: Vec<usize>,
    pub disk_fallback_files: Vec<FileEntry>,
    pub unmatched: Vec<String>,
}

fn is_explicit_absolute_query(clean: &str) -> bool {
    let bytes = clean.as_bytes();
    let is_win_drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && bytes[2] == b'/';
    is_win_drive || clean.starts_with('/') || Path::new(clean).is_absolute()
}

fn resolve_disk_fallback_entry(
    project_root: &Path,
    rel_query: &str,
    large_threshold_bytes: u64,
) -> Option<Result<FileEntry, String>> {
    let clean = rel_query.trim().replace('\\', "/");
    if clean.is_empty() {
        return None;
    }

    let is_abs = is_explicit_absolute_query(&clean);
    let candidate = if is_abs {
        let p = PathBuf::from(&clean);
        if p.components().any(|c| matches!(c, Component::ParentDir)) {
            return None;
        }
        p
    } else {
        if clean.contains(':') {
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
        joined
    };

    if !candidate.is_file() {
        return None;
    }

    let canon_root = dunce::canonicalize(project_root).ok()?;
    let canon_candidate = dunce::canonicalize(&candidate).ok()?;
    let inside_root = canon_candidate.starts_with(&canon_root);
    if !is_abs && !inside_root {
        return None;
    }

    if is_likely_binary_file(&canon_candidate) {
        return Some(Err(format!("{} (binary file skipped)", rel_query)));
    }

    let rel_path = if inside_root {
        canon_candidate
            .strip_prefix(&canon_root)
            .unwrap_or(&candidate)
            .to_string_lossy()
            .replace('\\', "/")
    } else {
        canon_candidate.to_string_lossy().replace('\\', "/")
    };
    let abs_path = if inside_root {
        project_root.join(&rel_path)
    } else {
        canon_candidate.clone()
    };
    let filename = canon_candidate
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| rel_path.clone());
    let extension = Path::new(&filename)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_else(|| "(none)".to_string());
    let size = fs::metadata(&canon_candidate).map(|m| m.len()).unwrap_or(0);
    let is_large = large_threshold_bytes > 0 && size > large_threshold_bytes;
    let outline_supported = is_outline_supported_ext(&extension);

    Some(Ok(FileEntry {
        abs_path,
        rel_path,
        filename,
        extension,
        size,
        selected: true,
        outline_selected: false,
        is_large,
        outline_supported,
    }))
}

pub fn match_files_with_disk_fallback(
    raw_input: &str,
    files: &[FileEntry],
    project_root: &Path,
    large_file_auto_exclude_kb: usize,
) -> PathQueryMatchResult {
    let mut matched_set: HashSet<usize> = HashSet::new();
    let mut disk_fallback_files: Vec<FileEntry> = Vec::new();
    let mut disk_seen_keys: HashSet<String> = HashSet::new();
    let mut unmatched: Vec<String> = Vec::new();
    let large_threshold_bytes = (large_file_auto_exclude_kb as u64) * 1024;

    let existing_by_low: HashMap<String, usize> = files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.rel_path.to_lowercase(), i))
        .collect();

    for raw_ln in raw_input.lines() {
        let q = clean_path_query_line(raw_ln, project_root);
        if q.is_empty() {
            continue;
        }
        let q_low = q.to_lowercase();

        let mut hits: Vec<usize> = files
            .iter()
            .enumerate()
            .filter(|(_, f)| f.rel_path.to_lowercase() == q_low)
            .map(|(i, _)| i)
            .collect();

        if hits.is_empty() {
            let suffix = format!("/{}", q_low);
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.rel_path.to_lowercase().ends_with(&suffix))
                .map(|(i, _)| i)
                .collect();
        }

        if hits.is_empty() && !q_low.contains('/') {
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.filename.to_lowercase() == q_low)
                .map(|(i, _)| i)
                .collect();
            if hits.is_empty() && !q_low.contains('.') {
                hits = files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        Path::new(&f.filename)
                            .file_stem()
                            .map(|s| s.to_string_lossy().to_lowercase() == q_low)
                            .unwrap_or(false)
                    })
                    .map(|(i, _)| i)
                    .collect();
            }
        }

        if hits.is_empty() && q_low.len() >= 3 {
            hits = files
                .iter()
                .enumerate()
                .filter(|(_, f)| f.rel_path.to_lowercase().contains(&q_low))
                .map(|(i, _)| i)
                .collect();
        }

        if !hits.is_empty() {
            for idx in hits {
                matched_set.insert(idx);
            }
            continue;
        }

        match resolve_disk_fallback_entry(project_root, &q, large_threshold_bytes) {
            Some(Ok(entry)) => {
                let key = entry.rel_path.to_lowercase();
                if let Some(&existing_idx) = existing_by_low.get(&key) {
                    matched_set.insert(existing_idx);
                } else if disk_seen_keys.insert(key) {
                    disk_fallback_files.push(entry);
                }
            }
            Some(Err(reason)) => {
                unmatched.push(reason);
            }
            None => {
                unmatched.push(q);
            }
        }
    }

    let mut matched_indices: Vec<usize> = matched_set.into_iter().collect();
    matched_indices.sort_unstable();
    disk_fallback_files
        .sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));

    PathQueryMatchResult {
        matched_indices,
        disk_fallback_files,
        unmatched,
    }
}

pub fn collect_extension_counts(files: &[FileEntry]) -> Vec<(String, usize, bool)> {
    let mut map: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for f in files {
        let entry = map.entry(f.extension.clone()).or_insert((0, 0));
        entry.0 += 1;
        if f.selected {
            entry.1 += 1;
        }
    }
    let mut list: Vec<(String, usize, bool)> = map
        .into_iter()
        .map(|(ext, (tot, sel))| (ext, tot, sel > 0))
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_env_excluded_by_default_but_env_example_and_github_kept() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".github/workflows")).unwrap();
        fs::write(root.join(".env"), "SECRET=123\n").unwrap();
        fs::write(root.join(".env.local"), "SECRET=456\n").unwrap();
        fs::write(root.join("private.pem"), "-----BEGIN PRIVATE KEY-----\n").unwrap();
        fs::write(root.join(".env.example"), "API_KEY=your_api_key\n").unwrap();
        fs::write(root.join(".github/workflows/ci.yml"), "name: CI\n").unwrap();

        let files = scan_project_files(root, &ProjectRuleConfig::default());
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(!rels.contains(&".env"));
        assert!(!rels.contains(&".env.local"));
        assert!(!rels.contains(&"private.pem"));
        assert!(rels.contains(&".env.example"));
        assert!(rels.contains(&".github/workflows/ci.yml"));
    }

    #[test]
    fn test_code_scan_excludes_images_and_image_scan_is_opt_in() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("plots")).unwrap();
        fs::write(root.join("plots/chart.png"), [0x89, b'P', b'N', b'G', 0x00, 0x01]).unwrap();
        fs::write(root.join("plots/photo.webp"), [b'R', b'I', b'F', b'F', 0x00, 0x02]).unwrap();
        fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let code_files = scan_project_files(root, &rules);
        assert_eq!(code_files.len(), 1);
        assert_eq!(code_files[0].rel_path, "main.rs");

        let images = scan_project_images(root, &rules, 100);
        let img_rels: Vec<&str> = images.iter().map(|f| f.rel_path.as_str()).collect();
        assert_eq!(img_rels, vec!["plots/chart.png", "plots/photo.webp"]);
        assert!(images.iter().all(|f| f.is_image() && !f.selected));

        let capped = scan_project_images(root, &rules, 1);
        assert_eq!(capped.len(), 1);
    }

    #[test]
    fn test_disk_fallback_allows_explicit_external_absolute_path() {
        let dir = tempdir().unwrap();
        let project = dir.path().join("project");
        let external = dir.path().join("external_tools");
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(&external).unwrap();

        fs::write(project.join("main.rs"), "fn main() {}\n").unwrap();
        let ext_py = external.join("plan_abc.py");
        fs::write(&ext_py, "def run():\n    return 1\n").unwrap();

        let scanned = scan_project_files(&project, &ProjectRuleConfig::default());
        let query = format!("main.rs\n{}\n../external_tools/plan_abc.py", ext_py.display());
        let res = match_files_with_disk_fallback(&query, &scanned, &project, 100);

        assert_eq!(res.matched_indices.len(), 1);
        assert_eq!(res.disk_fallback_files.len(), 1);
        assert_eq!(res.disk_fallback_files[0].filename, "plan_abc.py");
        assert!(res.disk_fallback_files[0].outline_supported);
        assert!(res.disk_fallback_files[0].abs_path.is_file());
        assert!(res
            .unmatched
            .contains(&"../external_tools/plan_abc.py".to_string()));
    }
}

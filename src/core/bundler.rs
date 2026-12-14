use chrono::Local;
use regex::Regex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use walkdir::WalkDir;

use super::healer::{
    read_file_safely, MARKER_REPLACE, MARKER_SEARCH, TAG_END, TAG_PATCH, TAG_START,
};
use super::history::list_transactions;
use super::models::{AppConfig, FileEntry, ProjectRuleConfig};
use super::skeleton::{extract_file_outline, is_outline_supported_ext, is_outline_supported_path};

const DEFAULT_IGNORE_DIRS: &[&str] = &[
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
];

const DEFAULT_IGNORE_FILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "Cargo.lock",
    "poetry.lock",
    "uv.lock",
    ".DS_Store",
    "Thumbs.db",
];

const SUPPORTED_EXTS: &[&str] = &[
    ".rs", ".toml", ".ts", ".tsx", ".js", ".jsx", ".mts", ".cts", ".mjs", ".cjs",
    ".css", ".scss", ".sass", ".less", ".html", ".vue", ".svelte", ".json",
    ".yaml", ".yml", ".py", ".pyw", ".cs", ".xaml", ".csproj", ".sln",
    ".sql", ".prisma", ".graphql", ".proto", ".sh", ".ps1", ".bat", ".cmd", ".vbs",
    ".md", ".mdx", ".cfg", ".ini", ".xml", ".go", ".java", ".kt",
    ".c", ".cpp", ".h", ".hpp", ".php", ".rb", ".swift", ".dart",
    ".log", ".txt", ".env", ".csv", ".tsv", ".conf", ".properties", ".dockerfile", ".gitignore",
];

const SUPPORTED_SPECIAL_FILES: &[&str] = &[
    "dockerfile",
    "makefile",
    ".gitignore",
    ".env.example",
    ".nvmrc",
    ".npmrc",
    ".prettierrc",
    ".eslintrc",
    ".editorconfig",
    "procfile",
];

fn is_ignored_file_pattern(filename: &str) -> bool {
    let low = filename.to_lowercase();
    low.ends_with(".min.js")
        || low.ends_with(".min.css")
        || low.ends_with(".map")
        || low.ends_with(".tsbuildinfo")
}

struct GitignoreRule {
    negated: bool,
    dir_only: bool,
    regex: Regex,
}

struct GitignoreMatcher {
    rules: Vec<GitignoreRule>,
}

impl GitignoreMatcher {
    fn from_project_root(project_root: &Path) -> Self {
        let mut rules = Vec::new();
        let gi_path = project_root.join(".gitignore");
        if let Ok(content) = fs::read_to_string(&gi_path) {
            for raw_line in content.lines() {
                if let Some(rule) = Self::compile_rule(raw_line) {
                    rules.push(rule);
                }
            }
        }
        Self { rules }
    }

    fn compile_rule(raw_line: &str) -> Option<GitignoreRule> {
        let mut line = raw_line.trim().replace('\\', "/");
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let negated = if let Some(rest) = line.strip_prefix('!') {
            line = rest.to_string();
            true
        } else {
            false
        };
        let dir_only = if let Some(rest) = line.strip_suffix('/') {
            line = rest.to_string();
            true
        } else {
            false
        };
        if line.is_empty() {
            return None;
        }

        let anchored = line.starts_with('/') || line.contains('/');
        let pattern = line.trim_start_matches('/');
        let glob_re = glob_to_regex(pattern);
        let full_re = if anchored {
            format!("^{}(?:/.*)?$", glob_re)
        } else {
            format!("(?:^|/){}(?:/.*)?$", glob_re)
        };

        let regex = Regex::new(&full_re).ok()?;
        Some(GitignoreRule {
            negated,
            dir_only,
            regex,
        })
    }

    fn is_ignored(&self, rel_path: &str, is_dir: bool) -> bool {
        if self.rules.is_empty() {
            return false;
        }
        let norm = rel_path.replace('\\', "/");
        let mut ignored = false;
        for rule in &self.rules {
            if rule.dir_only && !is_dir {
                // Also match files inside an ignored directory
                if !norm.contains('/') {
                    continue;
                }
            }
            if rule.regex.is_match(&norm) {
                ignored = !rule.negated;
            }
        }
        ignored
    }
}

fn glob_to_regex(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() * 2);
    let mut i = 0usize;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    if i + 2 < chars.len() && chars[i + 2] == '/' {
                        out.push_str("(?:.*/)?");
                        i += 3;
                    } else {
                        out.push_str(".*");
                        i += 2;
                    }
                } else {
                    out.push_str("[^/]*");
                    i += 1;
                }
            }
            '?' => {
                out.push_str("[^/]");
                i += 1;
            }
            c => {
                out.push_str(&regex::escape(&c.to_string()));
                i += 1;
            }
        }
    }
    out
}

pub fn canonical_key(path: &Path) -> String {
    let s = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

fn config_file_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".smartpatch_rs_config.json")
}

pub fn load_app_config() -> AppConfig {
    fs::read_to_string(config_file_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_app_config(cfg: &AppConfig) {
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(config_file_path(), json);
    }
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

pub fn scan_project_files(project_root: &Path, rules: &ProjectRuleConfig) -> Vec<FileEntry> {
    scan_project_files_preserving(project_root, rules, None, None)
}

pub fn scan_project_files_preserving(
    project_root: &Path,
    rules: &ProjectRuleConfig,
    prev_selection: Option<&HashMap<String, bool>>,
    prev_outline_selection: Option<&HashMap<String, bool>>,
) -> Vec<FileEntry> {
    let ignore_dirs: HashSet<&str> = DEFAULT_IGNORE_DIRS.iter().copied().collect();
    let ignore_files: HashSet<&str> = DEFAULT_IGNORE_FILES.iter().copied().collect();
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

    let gitignore = if rules.respect_gitignore {
        Some(GitignoreMatcher::from_project_root(project_root))
    } else {
        None
    };

    let large_threshold_bytes: u64 = (rules.large_file_auto_exclude_kb as u64) * 1024;
    let mut entries = Vec::new();

    for entry in WalkDir::new(project_root)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                if ignore_dirs.contains(name.as_ref()) || name.starts_with("Backup_") {
                    return false;
                }
                if let Some(gi) = &gitignore {
                    if let Ok(rel) = e.path().strip_prefix(project_root) {
                        let rel_s = rel.to_string_lossy().replace('\\', "/");
                        if gi.is_ignored(&rel_s, true) {
                            return false;
                        }
                    }
                }
            }
            true
        })
        .flatten()
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().to_string();
        if ignore_files.contains(filename.as_str()) || is_ignored_file_pattern(&filename) {
            continue;
        }

        let filename_low = filename.to_lowercase();
        let is_special = special_files.contains(filename_low.as_str());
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
            if !supported.contains(&e) {
                continue;
            }
            e
        };

        let abs_path = entry.path().to_path_buf();
        let rel_path = abs_path
            .strip_prefix(project_root)
            .unwrap_or(&abs_path)
            .to_string_lossy()
            .replace('\\', "/");

        if let Some(gi) = &gitignore {
            if gi.is_ignored(&rel_path, false) {
                continue;
            }
        }

        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        let is_large = large_threshold_bytes > 0 && size > large_threshold_bytes;
        let excluded_folder = matches_folder_rules(&rel_path, &rules.excluded_folders);
        let excluded_ext = disabled_exts.contains(&ext);

        let default_selected = !(excluded_folder || excluded_ext || is_large);
        let selected = prev_selection
            .and_then(|map| map.get(&rel_path.to_lowercase()).copied())
            .unwrap_or(default_selected);
        let outline_selected = prev_outline_selection
            .and_then(|map| map.get(&rel_path.to_lowercase()).copied())
            .unwrap_or(false)
            && is_outline_supported_ext(&ext);

        entries.push(FileEntry {
            abs_path,
            rel_path,
            filename,
            extension: ext,
            size,
            selected,
            outline_selected,
            is_large,
        });
    }

    entries.sort_by(|a, b| a.rel_path.to_lowercase().cmp(&b.rel_path.to_lowercase()));
    entries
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

#[derive(Debug, Clone, Default)]
pub struct PathQueryMatchResult {
    pub matched_indices: Vec<usize>,
    pub disk_fallback_files: Vec<FileEntry>,
    pub unmatched: Vec<String>,
}

fn is_likely_binary_file(path: &Path) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; 4096];
    let Ok(n) = f.read(&mut buf) else {
        return false;
    };
    buf[..n].contains(&0)
}

fn resolve_disk_fallback_entry(
    project_root: &Path,
    rel_query: &str,
    large_threshold_bytes: u64,
) -> Option<Result<FileEntry, String>> {
    let clean = rel_query.trim().replace('\\', "/");
    if clean.is_empty() || clean.starts_with('/') || clean.contains(':') {
        return None;
    }

    let mut candidate = project_root.to_path_buf();
    for comp in Path::new(&clean).components() {
        match comp {
            Component::Normal(seg) => candidate.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }

    if !candidate.is_file() {
        return None;
    }

    let canon_root = fs::canonicalize(project_root).ok()?;
    let canon_candidate = fs::canonicalize(&candidate).ok()?;
    if !canon_candidate.starts_with(&canon_root) {
        return None;
    }

    if is_likely_binary_file(&canon_candidate) {
        return Some(Err(format!("{} (file nhị phân - bỏ qua)", rel_query)));
    }

    let rel_path = canon_candidate
        .strip_prefix(&canon_root)
        .unwrap_or(&candidate)
        .to_string_lossy()
        .replace('\\', "/");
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

    Some(Ok(FileEntry {
        abs_path: project_root.join(&rel_path),
        rel_path,
        filename,
        extension,
        size,
        selected: true,
        outline_selected: false,
        is_large,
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
    format!(
        "=== BUNDLED CODE FILES (PART {}) ===\n\
         Generated at: {}\n\
         LUU Y CHO AI:\n\
         1. FULL FILE: {} <path>@@ ... {} <path>@@\n\
         2. SMART PATCH: {} <path>@@ kem cac khoi:\n\
         {}\n[code cu]\n====\n[code moi]\n{}\n\n{}",
        part,
        Local::now().format("%Y-%m-%d %H:%M:%S"),
        TAG_START,
        TAG_END,
        TAG_PATCH,
        MARKER_SEARCH,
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

pub fn build_single_bundle_text(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    include_handoff: bool,
) -> Result<String, String> {
    let effective_outlines = filter_effective_outline_files(selected_files, outline_files);
    if selected_files.is_empty() && effective_outlines.is_empty() {
        return Err("Chưa chọn file nào để copy.".into());
    }
    let handoff = if include_handoff {
        build_handoff_header(project_root)
    } else {
        String::new()
    };
    let mut out = format_bundle_header(1, &handoff);
    for (idx, file) in selected_files.iter().enumerate() {
        if let Some(code) = read_file_safely(&file.abs_path) {
            out.push_str(&format_bundle_file_block(idx, file, &code));
        }
    }
    if !effective_outlines.is_empty() {
        out.push_str(&format_outline_section_header());
        for file in effective_outlines {
            if let Some(code) = read_file_safely(&file.abs_path) {
                if let Some(outline) = extract_file_outline(&file.rel_path, &code) {
                    out.push_str(&format_outline_file_block(file, &outline));
                }
            }
        }
    }
    Ok(out)
}

pub fn bundle_selected_files(
    project_root: &Path,
    selected_files: &[&FileEntry],
    outline_files: &[&FileEntry],
    max_kb: usize,
    include_handoff: bool,
) -> Result<Vec<String>, String> {
    let effective_outlines = filter_effective_outline_files(selected_files, outline_files);
    if selected_files.is_empty() && effective_outlines.is_empty() {
        return Err("Chưa chọn file nào để gộp.".into());
    }
    let out_dir = project_root.join("WWtxt");
    fs::create_dir_all(&out_dir).map_err(|e| format!("Không thể tạo thư mục WWtxt: {}", e))?;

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

    for (idx, file) in selected_files.iter().enumerate() {
        let Some(code) = read_file_safely(&file.abs_path) else {
            continue;
        };
        let block = format_bundle_file_block(idx, file, &code);

        if cur_buf.len() + block.len() > max_bytes && cur_buf.len() > header_len {
            fs::write(out_dir.join(&cur_name), &cur_buf)
                .map_err(|e| format!("Lỗi ghi {}: {}", cur_name, e))?;
            created.push(cur_name);
            part += 1;
            cur_name = format!("CodeBundle_Merged_{}.txt", part);
            cur_buf = format_bundle_header(part, &handoff);
            header_len = cur_buf.len();
        }
        cur_buf.push_str(&block);
    }

    if !effective_outlines.is_empty() {
        let mut section_header_written = false;
        for file in effective_outlines {
            let Some(code) = read_file_safely(&file.abs_path) else {
                continue;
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
                    .map_err(|e| format!("Lỗi ghi {}: {}", cur_name, e))?;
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

    fs::write(out_dir.join(&cur_name), &cur_buf)
        .map_err(|e| format!("Lỗi ghi {}: {}", cur_name, e))?;
    created.push(cur_name);
    Ok(created)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let tmp = std::env::temp_dir().join(format!(
            "smartpatch_bundler_{}_{}",
            tag,
            Local::now().timestamp_nanos_opt().unwrap_or(1)
        ));
        fs::create_dir_all(&tmp).unwrap();
        tmp
    }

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
            },
        ];
        let query = "D:\\Projects\\demo\\src\\main.rs\n├── healer.rs (200 B)\nkhong_ton_tai.rs";
        let (matched, unmatched) = match_files_by_path_queries(query, &files, &root);
        assert_eq!(matched, vec![0, 1]);
        assert_eq!(unmatched, vec!["khong_ton_tai.rs".to_string()]);
    }

    #[test]
    fn test_packages_not_ignored_and_electron_dirs_ignored() {
        let tmp = make_temp_dir("electron");
        fs::create_dir_all(tmp.join("packages/ui/src")).unwrap();
        fs::create_dir_all(tmp.join("dist-electron")).unwrap();
        fs::create_dir_all(tmp.join("release")).unwrap();

        fs::write(tmp.join("packages/ui/src/Button.tsx"), "export const B = () => null;\n").unwrap();
        fs::write(tmp.join("dist-electron/main.js"), "console.log(1);\n").unwrap();
        fs::write(tmp.join("release/app.js"), "console.log(2);\n").unwrap();
        fs::write(tmp.join("bundle.min.js"), "var a=1;").unwrap();
        fs::write(tmp.join("Dockerfile"), "FROM node:20\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let files = scan_project_files(&tmp, &rules);
        let rels: Vec<&str> = files.iter().map(|f| f.rel_path.as_str()).collect();

        assert!(rels.contains(&"packages/ui/src/Button.tsx"));
        assert!(rels.contains(&"Dockerfile"));
        assert!(!rels.iter().any(|r| r.starts_with("dist-electron/")));
        assert!(!rels.iter().any(|r| r.starts_with("release/")));
        assert!(!rels.contains(&"bundle.min.js"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_gitignore_filtering() {
        let tmp = make_temp_dir("gitignore");
        fs::create_dir_all(tmp.join("src")).unwrap();
        fs::create_dir_all(tmp.join("local_data")).unwrap();

        fs::write(tmp.join(".gitignore"), "local_data/\n*.secret.json\n").unwrap();
        fs::write(tmp.join("src/index.ts"), "export const x = 1;\n").unwrap();
        fs::write(tmp.join("local_data/vocab.json"), "{}\n").unwrap();
        fs::write(tmp.join("src/keys.secret.json"), "{}\n").unwrap();

        let mut rules = ProjectRuleConfig::default();
        rules.respect_gitignore = true;
        let filtered = scan_project_files(&tmp, &rules);
        let rels: Vec<&str> = filtered.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(rels.contains(&"src/index.ts"));
        assert!(!rels.contains(&"local_data/vocab.json"));
        assert!(!rels.contains(&"src/keys.secret.json"));

        rules.respect_gitignore = false;
        let unfiltered = scan_project_files(&tmp, &rules);
        let rels2: Vec<&str> = unfiltered.iter().map(|f| f.rel_path.as_str()).collect();
        assert!(rels2.contains(&"local_data/vocab.json"));
        assert!(rels2.contains(&"src/keys.secret.json"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_large_file_auto_deselect_guard() {
        let tmp = make_temp_dir("large");
        fs::write(tmp.join("small.json"), "{\"a\": 1}\n").unwrap();
        let big = "a".repeat(5 * 1024);
        fs::write(tmp.join("big.json"), format!("{{\"data\": \"{}\"}}", big)).unwrap();

        let mut rules = ProjectRuleConfig::default();
        rules.large_file_auto_exclude_kb = 2;
        let files = scan_project_files(&tmp, &rules);

        let small = files.iter().find(|f| f.rel_path == "small.json").unwrap();
        let large = files.iter().find(|f| f.rel_path == "big.json").unwrap();
        assert!(!small.is_large && small.selected);
        assert!(large.is_large && !large.selected);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_preserve_selection_across_rescan() {
        let tmp = make_temp_dir("preserve");
        fs::write(tmp.join("a.ts"), "export const a = 1;\n").unwrap();
        fs::write(tmp.join("b.ts"), "export const b = 2;\n").unwrap();

        let rules = ProjectRuleConfig::default();
        let mut prev = HashMap::new();
        prev.insert("a.ts".to_string(), false);
        prev.insert("b.ts".to_string(), true);

        let mut prev_outline = HashMap::new();
        prev_outline.insert("a.ts".to_string(), true);

        let rescanned =
            scan_project_files_preserving(&tmp, &rules, Some(&prev), Some(&prev_outline));
        let a = rescanned.iter().find(|f| f.rel_path == "a.ts").unwrap();
        let b = rescanned.iter().find(|f| f.rel_path == "b.ts").unwrap();
        assert!(!a.selected);
        assert!(a.outline_selected);
        assert!(b.selected);
        assert!(!b.outline_selected);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_disk_fallback_extensions_gitignore_and_traversal() {
        let parent = make_temp_dir("fallback_parent");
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
        // launch_app.vbs is now scanned by default; temp/startup_profile.log is gitignored; scripts/run has no ext
        assert!(scanned.iter().any(|f| f.rel_path == "scripts/launch_app.vbs"));
        assert!(!scanned.iter().any(|f| f.rel_path == "temp/startup_profile.log"));
        assert!(!scanned.iter().any(|f| f.rel_path == "scripts/run"));

        let query = "scripts/launch_app.vbs\ntemp/startup_profile.log\nscripts/run\n../outside.txt\ndoes_not_exist.foo";
        let res = match_files_with_disk_fallback(query, &scanned, &root, 100);

        assert_eq!(res.matched_indices.len(), 1);
        assert_eq!(scanned[res.matched_indices[0]].rel_path, "scripts/launch_app.vbs");

        let fallback_rels: Vec<&str> = res
            .disk_fallback_files
            .iter()
            .map(|f| f.rel_path.as_str())
            .collect();
        assert!(fallback_rels.contains(&"temp/startup_profile.log"));
        assert!(fallback_rels.contains(&"scripts/run"));
        let run_entry = res
            .disk_fallback_files
            .iter()
            .find(|f| f.rel_path == "scripts/run")
            .unwrap();
        assert_eq!(run_entry.extension, "(none)");

        assert!(res.unmatched.contains(&"../outside.txt".to_string()));
        assert!(res.unmatched.contains(&"does_not_exist.foo".to_string()));

        let _ = fs::remove_dir_all(&parent);
    }

    #[test]
    fn test_bundle_full_and_outline_without_duplication() {
        let tmp = make_temp_dir("bundle_outline");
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
        let files = scan_project_files(&tmp, &rules);
        let main_f = files.iter().find(|f| f.rel_path == "src/main.rs").unwrap();
        let helper_f = files.iter().find(|f| f.rel_path == "src/helper.rs").unwrap();

        // Pass main_f in both full and outline to verify precedence & no duplication
        let bundled =
            build_single_bundle_text(&tmp, &[main_f], &[main_f, helper_f], false).unwrap();

        assert!(bundled.contains("println!(\"full body\")"));
        assert!(bundled.contains("=== RELATED CONTEXT (SYMBOL OUTLINE ONLY - READ-ONLY REFERENCE) ==="));
        assert!(bundled.contains("--- OUTLINE: src/helper.rs ---"));
        assert!(bundled.contains("pub fn compute(x: i32) -> i32 { ... }"));
        assert!(!bundled.contains("hidden_impl"));
        assert!(!bundled.contains("--- OUTLINE: src/main.rs ---"));

        let _ = fs::remove_dir_all(&tmp);
    }
}

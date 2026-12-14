use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn default_true() -> bool {
    true
}

fn default_max_bundle_kb() -> usize {
    200
}

fn default_large_file_kb() -> usize {
    100
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatchStatus {
    FullFileReady,
    PatchExactReady,
    AlreadyApplied,
    ReviewRequired,
    StaleSource,
    FailedNoFile,
    Failed,
}

impl PatchStatus {
    pub fn badge(&self) -> &'static str {
        match self {
            PatchStatus::FullFileReady => "FULL",
            PatchStatus::PatchExactReady => "PATCH OK",
            PatchStatus::AlreadyApplied => "SYNCED",
            PatchStatus::ReviewRequired => "REVIEW",
            PatchStatus::StaleSource => "STALE",
            PatchStatus::FailedNoFile => "MISSING",
            PatchStatus::Failed => "FAILED",
        }
    }

    pub fn auto_select(&self) -> bool {
        matches!(self, PatchStatus::FullFileReady | PatchStatus::PatchExactReady)
    }

    pub fn allow_apply(&self) -> bool {
        matches!(
            self,
            PatchStatus::FullFileReady
                | PatchStatus::PatchExactReady
                | PatchStatus::ReviewRequired
        )
    }

    pub fn is_failed(&self) -> bool {
        matches!(self, PatchStatus::Failed | PatchStatus::FailedNoFile)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiffLineKind {
    Hunk,
    Added,
    Removed,
    #[default]
    Context,
}

#[derive(Debug, Clone)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DiffStats {
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone)]
pub struct SideBySideRow {
    pub is_hunk: bool,
    pub hunk_text: String,
    pub left_line: Option<usize>,
    pub left_text: String,
    pub left_kind: DiffLineKind,
    pub right_line: Option<usize>,
    pub right_text: String,
    pub right_kind: DiffLineKind,
}

#[derive(Debug, Clone)]
pub struct FileEntry {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub filename: String,
    pub extension: String,
    pub size: u64,
    pub selected: bool,
    pub outline_selected: bool,
    pub is_large: bool,
}

#[derive(Debug, Clone)]
pub struct PatchBlockResult {
    pub block_index: usize,
    pub status: PatchStatus,
    pub algo_used: u8,
    pub matched_line_start: usize,
    pub matched_line_end: usize,
    pub detail: String,
    pub raw_search: String,
    pub raw_replace: String,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct RestoreItem {
    pub target_path: PathBuf,
    pub rel_path: String,
    pub original_content: String,
    pub final_content: String,
    pub source_sha256: String,
    pub is_patch: bool,
    pub is_new_file: bool,
    pub ambiguous_sequence: bool,
    pub op_count: usize,
    pub status: PatchStatus,
    pub selected: bool,
    pub note: String,
    pub block_results: Vec<PatchBlockResult>,
    pub cached_diff: Vec<DiffLine>,
    pub cached_sbs: Vec<SideBySideRow>,
    pub diff_stats: DiffStats,
    pub hunk_indices: Vec<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TxFileEntry {
    pub rel_path: String,
    pub existed_before: bool,
    pub operation: String,
    pub checksum_before: String,
    pub checksum_after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransactionManifest {
    pub transaction_id: String,
    pub sequence_number: u64,
    pub timestamp: String,
    pub project_root: String,
    pub project_fingerprint: String,
    pub summary: String,
    pub note: String,
    pub files: Vec<TxFileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectRuleConfig {
    #[serde(default)]
    pub excluded_folders: Vec<String>,
    #[serde(default)]
    pub disabled_extensions: Vec<String>,
    #[serde(default)]
    pub presets: BTreeMap<String, Vec<String>>,
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,
    #[serde(default = "default_large_file_kb")]
    pub large_file_auto_exclude_kb: usize,
    #[serde(default)]
    pub extra_extensions: Vec<String>,
}

impl Default for ProjectRuleConfig {
    fn default() -> Self {
        Self {
            excluded_folders: Vec::new(),
            disabled_extensions: Vec::new(),
            presets: BTreeMap::new(),
            respect_gitignore: true,
            large_file_auto_exclude_kb: default_large_file_kb(),
            extra_extensions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub recent_projects: Vec<String>,
    #[serde(default)]
    pub project_rules: BTreeMap<String, ProjectRuleConfig>,
    #[serde(default)]
    pub theme_mode: ThemeMode,
    #[serde(default = "default_max_bundle_kb")]
    pub max_bundle_kb: usize,
    #[serde(default = "default_true")]
    pub include_handoff: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_projects: Vec::new(),
            project_rules: BTreeMap::new(),
            theme_mode: ThemeMode::Dark,
            max_bundle_kb: default_max_bundle_kb(),
            include_handoff: true,
        }
    }
}

pub fn format_bytes(size: u64) -> String {
    if size < 1024 {
        format!("{} B", size)
    } else if size < 1024 * 1024 {
        format!("{:.1} KB", size as f64 / 1024.0)
    } else {
        format!("{:.2} MB", size as f64 / (1024.0 * 1024.0))
    }
}

pub fn estimate_tokens(bytes: u64) -> usize {
    if bytes == 0 {
        return 0;
    }
    ((bytes as f64) / 3.8).ceil() as usize
}

pub fn format_tokens(tokens: usize) -> String {
    if tokens < 1_000 {
        format!("~{} tok", tokens)
    } else if tokens < 1_000_000 {
        format!("~{:.1}k tok", tokens as f64 / 1_000.0)
    } else {
        format!("~{:.2}M tok", tokens as f64 / 1_000_000.0)
    }
}

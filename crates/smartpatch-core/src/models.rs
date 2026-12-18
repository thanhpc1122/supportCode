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

fn default_context_budget() -> usize {
    128_000
}

fn default_locale() -> String {
    "vi".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DiffLineKind {
    Hunk,
    Added,
    Removed,
    #[default]
    Context,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InlineSpan {
    pub text: String,
    pub emphasized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub kind: DiffLineKind,
    pub old_line: Option<usize>,
    pub new_line: Option<usize>,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inline_spans: Vec<InlineSpan>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffStats {
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SideBySideRow {
    pub is_hunk: bool,
    pub hunk_text: String,
    pub left_line: Option<usize>,
    pub left_text: String,
    pub left_kind: DiffLineKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_spans: Vec<InlineSpan>,
    pub right_line: Option<usize>,
    pub right_text: String,
    pub right_kind: DiffLineKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub right_spans: Vec<InlineSpan>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FileEntry {
    pub abs_path: PathBuf,
    pub rel_path: String,
    pub filename: String,
    pub extension: String,
    pub size: u64,
    pub selected: bool,
    pub outline_selected: bool,
    pub is_large: bool,
    #[serde(default)]
    pub outline_supported: bool,
}

impl FileEntry {
    pub fn is_image(&self) -> bool {
        crate::scanner::is_image_ext(&self.extension)
    }
}

impl Serialize for FileEntry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct FileEntryWire<'a> {
            abs_path: &'a PathBuf,
            rel_path: &'a str,
            filename: &'a str,
            extension: &'a str,
            size: u64,
            selected: bool,
            outline_selected: bool,
            is_large: bool,
            outline_supported: bool,
            is_image: bool,
        }

        FileEntryWire {
            abs_path: &self.abs_path,
            rel_path: &self.rel_path,
            filename: &self.filename,
            extension: &self.extension,
            size: self.size,
            selected: self.selected,
            outline_selected: self.outline_selected,
            is_large: self.is_large,
            outline_supported: self.outline_supported,
            is_image: self.is_image(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    #[serde(default)]
    pub error_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    #[serde(default = "default_context_budget")]
    pub context_budget_tokens: usize,
    #[serde(default)]
    pub auto_skeleton_enabled: bool,
    #[serde(default = "default_locale")]
    pub locale: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            recent_projects: Vec::new(),
            project_rules: BTreeMap::new(),
            theme_mode: ThemeMode::Dark,
            max_bundle_kb: default_max_bundle_kb(),
            include_handoff: true,
            context_budget_tokens: default_context_budget(),
            auto_skeleton_enabled: false,
            locale: default_locale(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedStack {
    pub id: String,
    pub label: String,
    pub frameworks: Vec<String>,
    pub markers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanguageStat {
    pub language: String,
    pub file_count: usize,
    pub bytes: u64,
    pub share_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubprojectInfo {
    pub rel_path: String,
    pub stack: String,
    pub marker: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectProfile {
    pub primary_stack: String,
    pub stacks: Vec<DetectedStack>,
    pub is_monorepo: bool,
    pub subprojects: Vec<SubprojectInfo>,
    pub languages: Vec<LanguageStat>,
    pub total_files: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SecretFinding {
    pub rel_path: String,
    pub line: usize,
    pub rule_id: String,
    pub description: String,
    pub masked_preview: String,
    pub entropy: Option<f64>,
    #[serde(skip_serializing)]
    pub raw_secret: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretAction {
    Block,
    Redact,
    Deselect,
    Allow,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuzzyCandidate {
    pub rank: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub similarity: f64,
    pub context_start_line: usize,
    pub context: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurgicalFailure {
    pub hunk_id: String,
    pub file_path: String,
    pub error_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_search: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intended_replace: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar_paths: Vec<String>,
    #[serde(default)]
    pub candidates: Vec<FuzzyCandidate>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApplyReport {
    pub schema_version: u32,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tx_id: Option<String>,
    pub applied_files: usize,
    pub applied_hunks: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub already_applied_hunks: usize,
    pub failed_hunks_count: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub auto_healed_fixes: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied_file_paths: Vec<String>,
    pub failures: Vec<SurgicalFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoSkeletonResult {
    pub converted_paths: Vec<String>,
    pub full_tokens: usize,
    pub outline_tokens: usize,
    pub total_tokens: usize,
    pub budget_tokens: usize,
    pub target_threshold_tokens: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RelatedOutlineSuggestion {
    pub rel_path: String,
    pub size: u64,
    pub imported_by: Vec<String>,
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

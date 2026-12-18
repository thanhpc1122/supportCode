import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';

export type ThemeMode = 'Dark' | 'Light';
export type PatchStatus =
  | 'FullFileReady'
  | 'PatchExactReady'
  | 'AlreadyApplied'
  | 'ReviewRequired'
  | 'StaleSource'
  | 'FailedNoFile'
  | 'Failed';

export type DiffLineKind = 'Hunk' | 'Added' | 'Removed' | 'Context';
export type SecretAction = 'block' | 'redact' | 'deselect' | 'allow';
export type VisualQualityPreset = 'light' | 'standard' | 'crisp';

export interface InlineSpan {
  text: string;
  emphasized: boolean;
}

export interface DiffLine {
  kind: DiffLineKind;
  old_line: number | null;
  new_line: number | null;
  text: string;
  inline_spans?: InlineSpan[];
}

export interface DiffStats {
  added: number;
  removed: number;
}

export interface SideBySideRow {
  is_hunk: boolean;
  hunk_text: string;
  left_line: number | null;
  left_text: string;
  left_kind: DiffLineKind;
  left_spans?: InlineSpan[];
  right_line: number | null;
  right_text: string;
  right_kind: DiffLineKind;
  right_spans?: InlineSpan[];
}

export interface FileEntry {
  abs_path: string;
  rel_path: string;
  filename: string;
  extension: string;
  size: number;
  selected: boolean;
  outline_selected: boolean;
  is_large: boolean;
  outline_supported: boolean;
}

export interface VisualImageMeta {
  abs_path: string;
  rel_path: string;
  filename: string;
  extension: string;
  size: number;
  modified_ms: number;
}

export interface ImageFolderSummary {
  dir_path: string;
  direct_image_count: number;
  direct_bytes: number;
  extension_counts: Record<string, number>;
}

export interface VisualImageItem {
  abs_path: string;
  rel_path: string;
  filename: string;
  extension: string;
  size: number;
  modified_ms: number;
  selected: boolean;
  note: string;
}

export interface PatchBlockResult {
  block_index: number;
  status: PatchStatus;
  algo_used: number;
  matched_line_start: number;
  matched_line_end: number;
  detail: string;
  raw_search: string;
  raw_replace: string;
  enabled: boolean;
  error_type: string | null;
}

export interface RestoreItem {
  target_path: string;
  rel_path: string;
  original_content: string;
  final_content: string;
  source_sha256: string;
  is_patch: boolean;
  is_new_file: boolean;
  ambiguous_sequence: boolean;
  op_count: number;
  status: PatchStatus;
  selected: boolean;
  note: string;
  block_results: PatchBlockResult[];
  cached_diff: DiffLine[];
  cached_sbs: SideBySideRow[];
  diff_stats: DiffStats;
  hunk_indices: number[];
}

export interface TxFileEntry {
  rel_path: string;
  existed_before: boolean;
  operation: string;
  checksum_before: string;
  checksum_after: string;
}

export interface TransactionManifest {
  transaction_id: string;
  sequence_number: number;
  timestamp: string;
  project_root: string;
  project_fingerprint: string;
  summary: string;
  note: string;
  files: TxFileEntry[];
}

export interface ProjectRuleConfig {
  excluded_folders: string[];
  disabled_extensions: string[];
  presets: Record<string, string[]>;
  respect_gitignore: boolean;
  large_file_auto_exclude_kb: number;
  extra_extensions: string[];
}

export interface AppConfig {
  recent_projects: string[];
  project_rules: Record<string, ProjectRuleConfig>;
  theme_mode: ThemeMode;
  max_bundle_kb: number;
  include_handoff: boolean;
  context_budget_tokens: number;
  auto_skeleton_enabled: boolean;
  locale: 'vi' | 'en';
}

export interface DetectedStack {
  id: string;
  label: string;
  frameworks: string[];
  markers: string[];
}

export interface LanguageStat {
  language: string;
  file_count: number;
  bytes: number;
  share_pct: number;
}

export interface ProjectProfile {
  primary_stack: string;
  stacks: DetectedStack[];
  is_monorepo: boolean;
  subprojects: { rel_path: string; stack: string; marker: string }[];
  languages: LanguageStat[];
  total_files: number;
  total_bytes: number;
}

export interface WatcherStatus {
  active: boolean;
  degraded: boolean;
  watched_dirs: number;
  message: string | null;
}

export interface WorkspaceSnapshot {
  project_root: string | null;
  config: AppConfig;
  rules: ProjectRuleConfig;
  profile: ProjectProfile;
  files: FileEntry[];
  ext_counts: [string, number, boolean][];
  pasted_blocks: string[];
  restore_items: RestoreItem[];
  transactions: TransactionManifest[];
  watcher_status: WatcherStatus;
}

export interface SecretFinding {
  rel_path: string;
  line: number;
  rule_id: string;
  description: string;
  masked_preview: string;
  entropy: number | null;
}

export interface BundleActionResponse {
  status: string;
  message: string;
  bytes: number;
  estimated_tokens: number;
  secrets_found: SecretFinding[];
  created_files: string[];
  visual_pdf_path?: string | null;
  visual_image_count?: number;
  visual_pdf_bytes?: number;
  scanned_images?: VisualImageMeta[];
  image_folders?: ImageFolderSummary[];
  truncated?: boolean;
  unmatched_paths?: string[];
  preview_data_url?: string | null;
}

export interface FilePreviewResult {
  rel_path: string;
  content: string;
  lines: number;
  tokens: number;
  is_outline: boolean;
}

export interface ScanPayloadResponse {
  items: RestoreItem[];
  pasted_blocks: string[];
  auto_healed_fixes: number;
  warnings: string[];
}

export interface PathQueryMatchResult {
  matched_indices: number[];
  disk_fallback_files: FileEntry[];
  unmatched: string[];
}

export interface AutoSkeletonResult {
  converted_paths: string[];
  full_tokens: number;
  outline_tokens: number;
  total_tokens: number;
  budget_tokens: number;
  target_threshold_tokens: number;
}

export interface CommitOutcome {
  manifest: TransactionManifest | null;
  committed_count: number;
  errors: string[];
}

export interface TxDiffResponse {
  lines: DiffLine[];
  sbs: SideBySideRow[];
  stats: DiffStats;
  hunk_indices: number[];
}

export interface RewindImpact {
  affected_milestones: number;
  files_to_restore: string[];
  files_to_delete: string[];
  externally_modified: string[];
}

export interface RewindResponse {
  undone_milestones: number;
  restored_files: number;
  deleted_files: number;
  safety_snapshot_path: string | null;
}

export interface FuzzyCandidate {
  rank: number;
  start_line: number;
  end_line: number;
  similarity: number;
  context_start_line: number;
  context: string;
}

export interface RelatedOutlineSuggestion {
  rel_path: string;
  size: number;
  imported_by: string[];
}

export const ipc = {
  pickProjectFolder: async (): Promise<string | null> => {
    const selected = await open({ directory: true, multiple: false, title: 'Select Project Root' });
    return typeof selected === 'string' ? selected : null;
  },
  pickVisualImages: async (defaultPath?: string | null): Promise<string[]> => {
    const selected = await open({
      multiple: true,
      directory: false,
      defaultPath: defaultPath ?? undefined,
      title: 'Select Images for VisualBundle.pdf',
      filters: [{ name: 'Images', extensions: ['png', 'jpg', 'jpeg', 'webp'] }],
    });
    if (!selected) return [];
    return Array.isArray(selected) ? selected : [selected];
  },
  pickVisualFolder: async (defaultPath?: string | null): Promise<string | null> => {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath: defaultPath ?? undefined,
      title: 'Select Image Folder to Scan',
    });
    return typeof selected === 'string' ? selected : null;
  },
  getWorkspaceSnapshot: () => invoke<WorkspaceSnapshot>('get_workspace_snapshot'),
  openProject: (path: string) => invoke<WorkspaceSnapshot>('open_project', { path }),
  rescanProject: (preserveSelection = true) =>
    invoke<WorkspaceSnapshot>('rescan_project', { preserveSelection }),
  updateFileModes: (updates: [string, boolean, boolean][]) =>
    invoke<WorkspaceSnapshot>('update_file_modes', { updates }),
  runAutoSkeleton: (budgetTokens: number, pinnedPaths: string[] = []) =>
    invoke<[AutoSkeletonResult, WorkspaceSnapshot]>('run_auto_skeleton', {
      budgetTokens,
      pinnedPaths,
    }),
  previewFile: (relPath: string, outline: boolean) =>
    invoke<FilePreviewResult>('preview_file', { relPath, outline }),
  matchPathsQuery: (rawInput: string) =>
    invoke<PathQueryMatchResult>('match_paths_query', { rawInput }),
  applyPathQuerySelection: (rawInput: string, replaceExisting: boolean) =>
    invoke<WorkspaceSnapshot>('apply_path_query_selection', { rawInput, replaceExisting }),
  scanSelectedSecrets: () => invoke<SecretFinding[]>('scan_selected_secrets'),
  executeBundleAction: (
    target:
      | 'clipboard'
      | 'wwtxt'
      | 'tree'
      | 'tree_prompt'
      | 'visual_pdf'
      | 'scan_visual_folder'
      | 'resolve_visual_paths'
      | 'scan_image_folders'
      | 'list_visual_dir'
      | 'preview_visual_image',
    secretAction: SecretAction,
    visualImages?: VisualImageItem[],
    opts?: {
      visualMaxDim?: number;
      visualJpegQuality?: number;
      visualFolder?: string;
      visualQuery?: string;
      visualLimit?: number;
    }
  ) =>
    invoke<BundleActionResponse>('execute_bundle_action', {
      target,
      secretAction,
      visualImages:
        visualImages && visualImages.length > 0
          ? visualImages.map((v) => ({
              abs_path: v.abs_path,
              rel_path: v.rel_path,
              note: v.note.trim() ? v.note.trim() : null,
            }))
          : null,
      visualMaxDim: opts?.visualMaxDim ?? null,
      visualJpegQuality: opts?.visualJpegQuality ?? null,
      visualFolder: opts?.visualFolder ?? null,
      visualQuery: opts?.visualQuery ?? null,
      visualLimit: opts?.visualLimit ?? null,
    }),
  pastePayloadBlock: (append: boolean, explicitText?: string) =>
    invoke<ScanPayloadResponse>('paste_payload_block', { append, explicitText: explicitText ?? null }),
  removePayloadBlock: (index?: number) =>
    invoke<ScanPayloadResponse>('remove_payload_block', { index: index ?? null }),
  togglePatchItemOrBlock: (
    itemIdx: number,
    opts: { itemSelected?: boolean; blockIdx?: number; blockEnabled?: boolean }
  ) =>
    invoke<RestoreItem[]>('toggle_patch_item_or_block', {
      itemIdx,
      itemSelected: opts.itemSelected ?? null,
      blockIdx: opts.blockIdx ?? null,
      blockEnabled: opts.blockEnabled ?? null,
    }),
  selectPatchItemsMode: (mode: 'safe' | 'all_valid' | 'none') =>
    invoke<RestoreItem[]>('select_patch_items_mode', { mode }),
  commitPatchQueue: (note: string) =>
    invoke<[CommitOutcome, WorkspaceSnapshot]>('commit_patch_queue', { note }),
  copyPatchFixPrompt: (surgical: boolean, itemIdx?: number) =>
    invoke<string>('copy_patch_fix_prompt', { surgical, itemIdx: itemIdx ?? null }),
  copyItemUnifiedDiff: (itemIdx: number) =>
    invoke<string>('copy_item_unified_diff', { itemIdx }),
  inspectTxDiff: (txId: string, relPath: string, compareVsDisk: boolean) =>
    invoke<TxDiffResponse>('inspect_tx_diff', { txId, relPath, compareVsDisk }),
  saveTxNote: (txId: string, newNote: string) =>
    invoke<TransactionManifest[]>('save_tx_note', { txId, newNote }),
  getRewindImpact: (txId: string, beforeTarget: boolean) =>
    invoke<RewindImpact>('get_rewind_impact', { txId, beforeTarget }),
  executeRewind: (txId: string, beforeTarget: boolean, createSafetyBackup: boolean) =>
    invoke<[RewindResponse, WorkspaceSnapshot]>('execute_rewind', {
      txId,
      beforeTarget,
      createSafetyBackup,
    }),
  restoreTxSingleFile: (txId: string, relPath: string, beforeChange: boolean) =>
    invoke<string>('restore_tx_single_file', { txId, relPath, beforeChange }),
  saveProjectRules: (rules: ProjectRuleConfig) =>
    invoke<WorkspaceSnapshot>('save_project_rules', { rules }),
  setThemeAndPreferences: (prefs: {
    themeMode?: ThemeMode;
    contextBudgetTokens?: number;
    autoSkeletonEnabled?: boolean;
    maxBundleKb?: number;
    includeHandoff?: boolean;
    locale?: 'vi' | 'en';
  }) => invoke<AppConfig>('set_theme_and_preferences', prefs),
  copyPromptTemplate: (learningMode: boolean) =>
    invoke<string>('copy_prompt_template', { learningMode }),
  openWwtxtFolder: () => invoke<void>('open_wwtxt_folder'),
  readClipboard: () => invoke<string>('read_clipboard'),
  getGitModifiedFiles: () => invoke<string[]>('get_git_modified_files'),
  inspectPatchFailure: (itemIdx: number, blockIdx: number) =>
    invoke<FuzzyCandidate[]>('inspect_patch_failure', { itemIdx, blockIdx }),
  suggestRelatedOutlines: () => invoke<RelatedOutlineSuggestion[]>('suggest_related_outlines'),
  onStaleDetected: (cb: (payload: { stale_paths: string[] }) => void): Promise<UnlistenFn> =>
    listen('smartpatch://stale-detected', (e) => cb(e.payload as { stale_paths: string[] })),
  onTreeUpdated: (
    cb: (payload: { changed_paths: string[]; rescan_required: boolean }) => void
  ): Promise<UnlistenFn> =>
    listen('smartpatch://tree-updated', (e) =>
      cb(e.payload as { changed_paths: string[]; rescan_required: boolean })
    ),
  onOpenProjectRequest: (cb: (path: string) => void): Promise<UnlistenFn> =>
    listen('smartpatch://open-project-request', (e) => cb(e.payload as string)),
};

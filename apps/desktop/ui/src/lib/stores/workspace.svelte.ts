import {
  ipc,
  type AppConfig,
  type FileEntry,
  type ImageFolderSummary,
  type ProjectProfile,
  type ProjectRuleConfig,
  type RestoreItem,
  type SecretAction,
  type SecretFinding,
  type ThemeMode,
  type TransactionManifest,
  type VisualImageItem,
  type VisualImageMeta,
  type VisualQualityPreset,
  type WatcherStatus,
  type WorkspaceSnapshot,
} from '../ipc';
import { i18n, t, type Locale } from '../i18n.svelte';

export type ActiveTab = 'bundle' | 'patch' | 'history';
export type LogLevel = 'info' | 'success' | 'warning' | 'error';

export interface LogEntry {
  id: number;
  timestamp: string;
  level: LogLevel;
  message: string;
}

export interface ToastItem {
  id: number;
  level: LogLevel;
  message: string;
  actionLabel?: string;
  onAction?: () => void;
}

export function estimateTokens(bytes: number): number {
  if (bytes <= 0) return 0;
  return Math.ceil(bytes / 3.8);
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

export function formatTokens(tokens: number): string {
  if (tokens < 1000) return `~${tokens} tok`;
  if (tokens < 1_000_000) return `~${(tokens / 1000).toFixed(1)}k tok`;
  return `~${(tokens / 1_000_000).toFixed(2)}M tok`;
}

export function computeBudgetBreakdown(files: FileEntry[], budgetTokens: number) {
  let fullBytes = 0;
  let outlineEstimatedBytes = 0;
  let fullCount = 0;
  let outlineCount = 0;

  for (const f of files) {
    if (f.selected) {
      fullCount += 1;
      fullBytes += f.size;
    } else if (f.outline_selected && f.outline_supported) {
      outlineCount += 1;
      outlineEstimatedBytes += Math.max(120, Math.round(f.size * 0.14));
    }
  }

  const fullTokens = estimateTokens(fullBytes);
  const outlineTokens = estimateTokens(outlineEstimatedBytes);
  const totalTokens = fullTokens + outlineTokens;
  const ratio = budgetTokens > 0 ? Math.min(1, totalTokens / budgetTokens) : 0;
  const fullRatio = budgetTokens > 0 ? Math.min(1, fullTokens / budgetTokens) : 0;
  const outlineRatio = budgetTokens > 0 ? Math.min(1 - fullRatio, outlineTokens / budgetTokens) : 0;

  return {
    fullCount,
    outlineCount,
    fullBytes,
    outlineEstimatedBytes,
    fullTokens,
    outlineTokens,
    totalTokens,
    ratio,
    fullRatio,
    outlineRatio,
    exceedsWarn: ratio >= 0.85,
  };
}

class WorkspaceStore {
  activeTab = $state<ActiveTab>('patch');
  projectRoot = $state<string | null>(null);
  config = $state<AppConfig>({
    recent_projects: [],
    project_rules: {},
    theme_mode: 'Dark',
    max_bundle_kb: 200,
    include_handoff: true,
    context_budget_tokens: 128_000,
    auto_skeleton_enabled: false,
    locale: 'vi',
  });
  rules = $state<ProjectRuleConfig>({
    excluded_folders: [],
    disabled_extensions: [],
    presets: {},
    respect_gitignore: true,
    large_file_auto_exclude_kb: 100,
    extra_extensions: [],
  });
  profile = $state<ProjectProfile>({
    primary_stack: 'Generic',
    stacks: [],
    is_monorepo: false,
    subprojects: [],
    languages: [],
    total_files: 0,
    total_bytes: 0,
  });
  files = $state<FileEntry[]>([]);
  extCounts = $state<[string, number, boolean][]>([]);
  pastedBlocks = $state<string[]>([]);
  restoreItems = $state<RestoreItem[]>([]);
  transactions = $state<TransactionManifest[]>([]);
  watcherStatus = $state<WatcherStatus>({
    active: false,
    degraded: false,
    watched_dirs: 0,
    message: null,
  });

  busyLabel = $state<string | null>(null);
  staleWarning = $state<boolean>(false);
  showActivityDrawer = $state<boolean>(false);
  logs = $state<LogEntry[]>([]);
  toasts = $state<ToastItem[]>([]);
  private seq = 0;

  // Opt-in Visual Bundle state (completely separate from code FileEntry list)
  bundleViewMode = $state<'code' | 'images'>('code');
  imageFolders = $state<ImageFolderSummary[]>([]);
  imageFoldersLoaded = $state<boolean>(false);
  imageFoldersLoading = $state<boolean>(false);
  loadedImageDirs = $state<Record<string, VisualImageMeta[]>>({});
  loadedDirTruncated = $state<Record<string, boolean>>({});
  visualImages = $state<VisualImageItem[]>([]);
  visualQuality = $state<VisualQualityPreset>('standard');
  visualScanTruncated = $state<boolean>(false);

  // Secret modal state
  pendingSecretFindings = $state<SecretFinding[]>([]);
  pendingBundleTarget = $state<'clipboard' | 'wwtxt' | null>(null);

  selectedVisualImages = $derived(this.visualImages.filter((v) => v.selected));
  budgetStats = $derived(computeBudgetBreakdown(this.files, this.config.context_budget_tokens));
  latestSequence = $derived(this.transactions[0]?.sequence_number ?? 0);
  failedPatchCount = $derived(
    this.restoreItems.filter((i) => i.status === 'Failed' || i.status === 'FailedNoFile').length
  );

  applySnapshot(snap: WorkspaceSnapshot) {
    this.projectRoot = snap.project_root;
    this.config = snap.config;
    this.rules = snap.rules;
    this.profile = snap.profile;
    this.files = snap.files;
    this.extCounts = snap.ext_counts;
    this.pastedBlocks = snap.pasted_blocks;
    this.restoreItems = snap.restore_items;
    this.transactions = snap.transactions;
    this.watcherStatus = snap.watcher_status;
    this.syncDocumentTheme();
    i18n.syncFromConfig(snap.config.locale);
  }

  syncDocumentTheme() {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute(
        'data-theme',
        this.config.theme_mode === 'Light' ? 'light' : 'dark'
      );
    }
  }

  pushLog(
    level: LogLevel,
    message: string,
    showToast = false,
    actionLabel?: string,
    onAction?: () => void
  ) {
    this.seq += 1;
    const id = this.seq;
    const timestamp = new Date().toTimeString().slice(0, 8);
    this.logs = [...this.logs.slice(-249), { id, timestamp, level, message }];
    if (showToast) {
      this.toasts = [...this.toasts.slice(-2), { id, level, message, actionLabel, onAction }];
      setTimeout(() => {
        this.dismissToast(id);
      }, 5000);
    }
  }

  dismissToast(id: number) {
    this.toasts = this.toasts.filter((item) => item.id !== id);
  }

  async init() {
    try {
      const snap = await ipc.getWorkspaceSnapshot();
      this.applySnapshot(snap);
      if (!snap.project_root && snap.config.recent_projects.length > 0) {
        await this.openProject(snap.config.recent_projects[0]);
      }
    } catch (e) {
      this.pushLog('error', t('app.initFailed', { error: String(e) }), true);
    }
  }

  async openProjectDialog() {
    const picked = await ipc.pickProjectFolder();
    if (picked) {
      await this.openProject(picked);
    }
  }

  async openProject(path: string) {
    this.busyLabel = t('app.scanning');
    try {
      const prevRoot = this.projectRoot;
      const snap = await ipc.openProject(path);
      if (prevRoot !== snap.project_root) {
        this.visualImages = [];
        this.imageFolders = [];
        this.imageFoldersLoaded = false;
        this.loadedImageDirs = {};
        this.loadedDirTruncated = {};
        this.bundleViewMode = 'code';
      }
      this.applySnapshot(snap);
      this.staleWarning = false;
      this.pushLog('success', t('app.openedProject', { count: snap.files.length }), true);
    } catch (e) {
      this.pushLog('error', String(e), true);
    } finally {
      this.busyLabel = null;
    }
  }

  async rescan(preserveSelection = true) {
    if (!this.projectRoot) return;
    this.busyLabel = t('app.refreshing');
    try {
      const snap = await ipc.rescanProject(preserveSelection);
      this.applySnapshot(snap);
      this.staleWarning = false;
      this.pushLog('info', t('app.rescanned', { count: snap.files.length }));
    } catch (e) {
      this.pushLog('error', String(e), true);
    } finally {
      this.busyLabel = null;
    }
  }

  async toggleTheme() {
    const next: ThemeMode = this.config.theme_mode === 'Dark' ? 'Light' : 'Dark';
    this.config = await ipc.setThemeAndPreferences({ themeMode: next });
    this.syncDocumentTheme();
  }

  async setLocale(next: Locale) {
    i18n.setLocale(next);
    try {
      this.config = await ipc.setThemeAndPreferences({ locale: next });
    } catch {
      this.config = { ...this.config, locale: next };
    }
  }

  async toggleLocale() {
    await this.setLocale(i18n.locale === 'vi' ? 'en' : 'vi');
  }

  async updatePreferences(prefs: {
    themeMode?: ThemeMode;
    contextBudgetTokens?: number;
    autoSkeletonEnabled?: boolean;
    maxBundleKb?: number;
    includeHandoff?: boolean;
    locale?: Locale;
  }) {
    this.config = await ipc.setThemeAndPreferences(prefs);
    this.syncDocumentTheme();
    if (prefs.locale) {
      i18n.syncFromConfig(prefs.locale);
    }
  }

  async setContextBudget(tokens: number) {
    this.config = await ipc.setThemeAndPreferences({ contextBudgetTokens: tokens });
    if (this.config.auto_skeleton_enabled) {
      await this.triggerAutoSkeleton();
    }
  }

  async toggleAutoSkeleton(enabled: boolean) {
    this.config = await ipc.setThemeAndPreferences({ autoSkeletonEnabled: enabled });
    if (enabled) {
      await this.triggerAutoSkeleton();
    }
  }

  async triggerAutoSkeleton() {
    try {
      const [res, snap] = await ipc.runAutoSkeleton(this.config.context_budget_tokens, []);
      this.applySnapshot(snap);
      if (res.converted_paths.length > 0) {
        this.pushLog(
          'success',
          t('app.autoSkeletonConverted', { count: res.converted_paths.length }),
          true
        );
      } else {
        this.pushLog('info', t('app.autoSkeletonAlreadyFits'), true);
      }
    } catch (e) {
      this.pushLog('error', String(e), true);
    }
  }

  private qualityParams(): { visualMaxDim: number; visualJpegQuality: number } {
    if (this.visualQuality === 'light') {
      return { visualMaxDim: 1200, visualJpegQuality: 75 };
    }
    if (this.visualQuality === 'crisp') {
      return { visualMaxDim: 2800, visualJpegQuality: 92 };
    }
    return { visualMaxDim: 2000, visualJpegQuality: 85 };
  }

  addVisualImageMetas(metas: VisualImageMeta[], selectNew = true) {
    const existing = new Set(this.visualImages.map((v) => v.abs_path.toLowerCase()));
    const added: VisualImageItem[] = [];
    for (const m of metas) {
      const key = m.abs_path.toLowerCase();
      if (!m.abs_path || existing.has(key)) continue;
      existing.add(key);
      added.push({
        abs_path: m.abs_path,
        rel_path: m.rel_path,
        filename: m.filename,
        extension: m.extension.toLowerCase(),
        size: m.size,
        modified_ms: m.modified_ms,
        selected: selectNew,
        note: '',
      });
    }
    if (added.length > 0) {
      this.visualImages = [...this.visualImages, ...added];
    }
    return added.length;
  }

  toggleVisualExtension(ext: string, enable: boolean) {
    const low = ext.toLowerCase();
    this.visualImages = this.visualImages.map((item) =>
      item.extension.toLowerCase() === low ? { ...item, selected: enable } : item
    );
  }

  updateVisualImageNote(absPath: string, note: string) {
    const key = absPath.toLowerCase();
    this.visualImages = this.visualImages.map((item) =>
      item.abs_path.toLowerCase() === key ? { ...item, note } : item
    );
  }

  async loadImageFolders(force = false) {
    if (!this.projectRoot) return;
    if (this.imageFoldersLoaded && !force) return;
    this.imageFoldersLoading = true;
    try {
      const res = await ipc.executeBundleAction('scan_image_folders', 'allow');
      this.imageFolders = res.image_folders ?? [];
      this.imageFoldersLoaded = true;
      if (force) {
        this.loadedImageDirs = {};
        this.loadedDirTruncated = {};
      }
    } catch (e) {
      this.pushLog('error', String(e), true);
    } finally {
      this.imageFoldersLoading = false;
    }
  }

  async loadVisualDir(relDir: string, force = false): Promise<VisualImageMeta[]> {
    if (!force && this.loadedImageDirs[relDir]) {
      return this.loadedImageDirs[relDir];
    }
    try {
      const res = await ipc.executeBundleAction('list_visual_dir', 'allow', undefined, {
        visualFolder: relDir,
        visualLimit: 500,
      });
      const list = res.scanned_images ?? [];
      this.loadedImageDirs = { ...this.loadedImageDirs, [relDir]: list };
      this.loadedDirTruncated = { ...this.loadedDirTruncated, [relDir]: Boolean(res.truncated) };
      return list;
    } catch (e) {
      this.pushLog('error', String(e), true);
      return [];
    }
  }

  setVisualMetaSelected(meta: VisualImageMeta, selected: boolean) {
    const key = meta.abs_path.toLowerCase();
    if (!selected) {
      this.visualImages = this.visualImages.filter((v) => v.abs_path.toLowerCase() !== key);
      return;
    }
    if (this.visualImages.some((v) => v.abs_path.toLowerCase() === key)) {
      this.visualImages = this.visualImages.map((v) =>
        v.abs_path.toLowerCase() === key ? { ...v, selected: true } : v
      );
      return;
    }
    this.visualImages = [
      ...this.visualImages,
      {
        abs_path: meta.abs_path,
        rel_path: meta.rel_path,
        filename: meta.filename,
        extension: meta.extension.toLowerCase(),
        size: meta.size,
        modified_ms: meta.modified_ms,
        selected: true,
        note: '',
      },
    ];
  }

  setVisualMetasSelected(metas: VisualImageMeta[], selected: boolean) {
    if (metas.length === 0) return;
    if (!selected) {
      const drop = new Set(metas.map((m) => m.abs_path.toLowerCase()));
      this.visualImages = this.visualImages.filter((v) => !drop.has(v.abs_path.toLowerCase()));
      return;
    }
    this.addVisualImageMetas(metas, true);
    const keep = new Set(metas.map((m) => m.abs_path.toLowerCase()));
    this.visualImages = this.visualImages.map((v) =>
      keep.has(v.abs_path.toLowerCase()) ? { ...v, selected: true } : v
    );
  }

  replaceVisualSelectionWithMetas(metas: VisualImageMeta[]) {
    this.visualImages = metas.map((m) => ({
      abs_path: m.abs_path,
      rel_path: m.rel_path,
      filename: m.filename,
      extension: m.extension.toLowerCase(),
      size: m.size,
      modified_ms: m.modified_ms,
      selected: true,
      note: '',
    }));
  }

  async toggleVisualFolderSelection(dirPath: string, selectAll: boolean) {
    const cleanDir = dirPath.replace(/\\/g, '/').replace(/^\/+|\/+$/g, '');
    const prefix = cleanDir ? `${cleanDir.toLowerCase()}/` : '';

    if (!selectAll) {
      this.visualImages = this.visualImages.filter((v) => {
        const relLow = v.rel_path.toLowerCase();
        if (!cleanDir) {
          return relLow.includes('/');
        }
        return !relLow.startsWith(prefix);
      });
      return;
    }

    if (!cleanDir) {
      const rootImages = await this.loadVisualDir('');
      this.setVisualMetasSelected(rootImages, true);
      return;
    }

    try {
      const res = await ipc.executeBundleAction('scan_visual_folder', 'allow', undefined, {
        visualFolder: cleanDir,
        visualLimit: 300,
      });
      const metas = res.scanned_images ?? [];
      this.setVisualMetasSelected(metas, true);
      if (res.truncated) {
        this.pushLog(
          'warning',
          i18n.locale === 'vi'
            ? `Thư mục "${cleanDir}" quá nhiều ảnh — đã giới hạn chọn 300 ảnh đầu tiên.`
            : `Folder "${cleanDir}" is large — capped selection at first 300 images.`,
          true
        );
      }
    } catch (e) {
      this.pushLog('error', String(e), true);
    }
  }

  clearVisualImages() {
    this.visualImages = [];
    this.visualScanTruncated = false;
  }

  async requestBundle(
    target: 'clipboard' | 'wwtxt' | 'tree' | 'tree_prompt' | 'visual_pdf',
    secretAction: SecretAction = 'block'
  ) {
    try {
      const res = await ipc.executeBundleAction(
        target,
        secretAction,
        this.selectedVisualImages,
        this.qualityParams()
      );
      if (res.status === 'secrets_blocked') {
        this.pendingSecretFindings = res.secrets_found;
        this.pendingBundleTarget = target === 'clipboard' || target === 'wwtxt' ? target : null;
        return;
      }
      if (res.status === 'error') {
        this.pushLog('error', res.message, true);
        return;
      }
      this.pendingSecretFindings = [];
      this.pendingBundleTarget = null;
      const openFolder = target === 'wwtxt' || target === 'visual_pdf';
      const detail =
        target === 'visual_pdf' || (res.estimated_tokens === 0 && (res.visual_pdf_bytes ?? 0) > 0)
          ? `${res.message} (${formatBytes(res.visual_pdf_bytes ?? res.bytes)})`
          : (res.visual_image_count ?? 0) > 0
            ? `${res.message} (${formatTokens(res.estimated_tokens)} · PDF ${formatBytes(res.visual_pdf_bytes ?? 0)})`
            : `${res.message} (${formatTokens(res.estimated_tokens)})`;
      this.pushLog(
        'success',
        detail,
        true,
        openFolder ? t('app.openWwtxt') : undefined,
        openFolder ? () => ipc.openWwtxtFolder() : undefined
      );
    } catch (e) {
      this.pushLog('error', String(e), true);
    }
  }
}

export const workspace = new WorkspaceStore();

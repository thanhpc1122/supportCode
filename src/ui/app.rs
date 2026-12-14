use chrono::Local;
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;

use crate::core::bundler::{
    canonical_key, collect_extension_counts, load_app_config, save_app_config,
    scan_project_files_preserving, PathQueryMatchResult,
};
use crate::core::healer::{
    read_file_safely, MARKER_REPLACE, MARKER_SEARCH, TAG_END, TAG_PATCH, TAG_START,
};
use crate::core::history::{
    commit_transaction, create_safety_backup_snapshot, list_transactions, rewind_to_transaction,
    CommitOutcome, RewindImpact,
};
use crate::core::models::{
    AppConfig, DiffLine, DiffStats, FileEntry, ProjectRuleConfig, RestoreItem, SideBySideRow,
    ThemeMode, TransactionManifest,
};
use crate::core::skeleton::{extract_file_outline, is_outline_supported_ext};

use super::theme::{
    apply_studio_theme, card_frame, cta_button, log_level_bg, log_level_color, status_pill,
    DiffViewMode, LogEntry, LogLevel, StudioPalette, ToastNotification,
};
use super::{tab_bundle, tab_patch, tab_restore};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Bundle,
    Patch,
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleSort {
    PathAsc,
    SizeDesc,
    SelectedFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptTemplate {
    StandardV4,
    ExplainAndPatch,
}

pub enum BgJobResult {
    ScanDone {
        root: PathBuf,
        files: Vec<FileEntry>,
        rules: ProjectRuleConfig,
    },
    CommitDone {
        outcome: CommitOutcome,
        items: Vec<RestoreItem>,
    },
    RewindDone {
        seq: u64,
        safety_path: Option<String>,
        result: Result<(usize, usize, usize), String>,
    },
}

pub struct SmartPatchApp {
    pub active_tab: ActiveTab,
    pub project_root: Option<PathBuf>,
    pub config: AppConfig,
    pub prompt_template: PromptTemplate,

    // Background worker channel
    pub bg_rx: Option<mpsc::Receiver<BgJobResult>>,
    pub bg_busy_label: Option<String>,

    // Tab 1: Context Bundler
    pub files: Vec<FileEntry>,
    pub bundle_search: String,
    pub only_selected_bundle: bool,
    pub bundle_sort: BundleSort,
    pub tree_view_mode: bool,
    pub show_file_preview: bool,
    pub bundle_preview_rel: Option<String>,
    pub bundle_preview_text: String,
    pub bundle_preview_lines: usize,
    pub bundle_preview_tokens: usize,
    pub show_path_selector: bool,
    pub path_selector_input: String,
    pub path_selector_cache_key: Option<(String, usize)>,
    pub path_selector_cache: PathQueryMatchResult,
    pub show_outline_selector: bool,
    pub outline_search: String,
    pub outline_ext_filter: String,
    pub outline_show_path_paste: bool,
    pub outline_path_input: String,
    pub outline_preview_rel: Option<String>,
    pub outline_cache: HashMap<String, String>,
    pub show_folder_exclusion: bool,
    pub folder_exclusion_input: String,
    pub extra_ext_input: String,
    pub preset_name_input: String,

    // Cached derived bundle state (avoid per-frame sort/count/clone)
    pub bundle_cache_dirty: bool,
    pub cached_visible_files: Vec<usize>,
    pub cached_ext_counts: Vec<(String, usize, bool)>,
    pub cached_selected_count: usize,
    pub cached_selected_bytes: u64,
    pub cached_outline_count: usize,
    pub cached_outline_bytes: u64,
    pub cached_max_file_size: u64,
    pub cached_rules: ProjectRuleConfig,

    // Tab 2: Paste & Diff Review
    pub pasted_blocks: Vec<String>,
    pub raw_payload: String,
    pub restore_items: Vec<RestoreItem>,
    pub patch_search: String,
    pub commit_note: String,
    pub selected_patch_idx: Option<usize>,
    pub diff_popout_idx: Option<usize>,
    pub show_raw_drawer: bool,
    pub raw_editor_buf: String,
    pub patch_diff_mode: DiffViewMode,
    pub patch_hunk_cursor: usize,
    pub patch_scroll_to_row: Option<usize>,

    // Tab 3: Time-Travel History
    pub transactions: Vec<TransactionManifest>,
    pub selected_tx_idx: Option<usize>,
    pub tx_selected_file: Option<String>,
    pub tx_compare_vs_disk: bool,
    pub tx_diff_mode: DiffViewMode,
    pub tx_hunk_cursor: usize,
    pub tx_scroll_to_row: Option<usize>,
    pub tx_diff_cache_key: Option<(String, String, bool)>,
    pub tx_diff_lines: Vec<DiffLine>,
    pub tx_diff_sbs: Vec<SideBySideRow>,
    pub tx_diff_stats: DiffStats,
    pub tx_diff_hunks: Vec<usize>,
    pub tx_diff_err: Option<String>,
    pub tx_note_edit_id: Option<String>,
    pub tx_note_edit_buf: String,
    pub pending_rewind: Option<(String, u64, bool)>,
    pub pending_rewind_impact: Option<RewindImpact>,
    pub rewind_create_safety_backup: bool,
    pub pending_single_restore: Option<(String, u64, String, bool)>,

    // Non-intrusive Toasts & Optional Activity Drawer
    pub toasts: Vec<ToastNotification>,
    pub toast_seq: u64,
    pub last_ui_time: f64,
    pub show_activity_drawer: bool,
    pub logs: Vec<LogEntry>,
}

impl SmartPatchApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_vietnamese_fonts(&cc.egui_ctx);
        let config = load_app_config();
        apply_studio_theme(&cc.egui_ctx, config.theme_mode);

        let mut app = Self {
            active_tab: ActiveTab::Patch,
            project_root: None,
            config,
            prompt_template: PromptTemplate::StandardV4,
            bg_rx: None,
            bg_busy_label: None,
            files: Vec::new(),
            bundle_search: String::new(),
            only_selected_bundle: false,
            bundle_sort: BundleSort::PathAsc,
            tree_view_mode: true,
            show_file_preview: false,
            bundle_preview_rel: None,
            bundle_preview_text: String::new(),
            bundle_preview_lines: 0,
            bundle_preview_tokens: 0,
            show_path_selector: false,
            path_selector_input: String::new(),
            path_selector_cache_key: None,
            path_selector_cache: PathQueryMatchResult::default(),
            show_outline_selector: false,
            outline_search: String::new(),
            outline_ext_filter: String::new(),
            outline_show_path_paste: false,
            outline_path_input: String::new(),
            outline_preview_rel: None,
            outline_cache: HashMap::new(),
            show_folder_exclusion: false,
            folder_exclusion_input: String::new(),
            extra_ext_input: String::new(),
            preset_name_input: String::new(),
            bundle_cache_dirty: true,
            cached_visible_files: Vec::new(),
            cached_ext_counts: Vec::new(),
            cached_selected_count: 0,
            cached_selected_bytes: 0,
            cached_outline_count: 0,
            cached_outline_bytes: 0,
            cached_max_file_size: 1,
            cached_rules: ProjectRuleConfig::default(),
            pasted_blocks: Vec::new(),
            raw_payload: String::new(),
            restore_items: Vec::new(),
            patch_search: String::new(),
            commit_note: String::new(),
            selected_patch_idx: None,
            diff_popout_idx: None,
            show_raw_drawer: false,
            raw_editor_buf: String::new(),
            patch_diff_mode: DiffViewMode::Unified,
            patch_hunk_cursor: 0,
            patch_scroll_to_row: None,
            transactions: Vec::new(),
            selected_tx_idx: None,
            tx_selected_file: None,
            tx_compare_vs_disk: false,
            tx_diff_mode: DiffViewMode::Unified,
            tx_hunk_cursor: 0,
            tx_scroll_to_row: None,
            tx_diff_cache_key: None,
            tx_diff_lines: Vec::new(),
            tx_diff_sbs: Vec::new(),
            tx_diff_stats: DiffStats::default(),
            tx_diff_hunks: Vec::new(),
            tx_diff_err: None,
            tx_note_edit_id: None,
            tx_note_edit_buf: String::new(),
            pending_rewind: None,
            pending_rewind_impact: None,
            rewind_create_safety_backup: true,
            pending_single_restore: None,
            toasts: Vec::new(),
            toast_seq: 0,
            last_ui_time: 0.0,
            show_activity_drawer: false,
            logs: Vec::new(),
        };

        app.log_info("Khởi động SmartPatch Studio V4.0.");
        if let Some(first_recent) = app.config.recent_projects.first().cloned() {
            let p = PathBuf::from(first_recent);
            if p.is_dir() {
                app.open_project(p, &cc.egui_ctx);
            }
        }
        app
    }

    pub fn push_log(&mut self, level: LogLevel, msg: impl Into<String>) {
        let m = msg.into();
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.logs.push(LogEntry {
            timestamp: ts,
            level,
            message: m,
        });
        if self.logs.len() > 250 {
            self.logs.drain(0..self.logs.len() - 250);
        }
    }

    pub fn push_toast(
        &mut self,
        level: LogLevel,
        msg: impl Into<String>,
        action_label: Option<String>,
        action_open_wwtxt: bool,
    ) {
        let text = msg.into();
        self.push_log(level, text.clone());
        self.toast_seq += 1;
        self.toasts.push(ToastNotification {
            id: self.toast_seq,
            level,
            message: text,
            action_label,
            action_open_wwtxt,
            created_at: self.last_ui_time,
        });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn log_info(&mut self, msg: impl Into<String>) {
        self.push_log(LogLevel::Info, msg);
    }

    pub fn log_ok(&mut self, msg: impl Into<String>) {
        self.push_toast(LogLevel::Success, msg, None, false);
    }

    pub fn log_warn(&mut self, msg: impl Into<String>) {
        self.push_toast(LogLevel::Warning, msg, None, false);
    }

    pub fn log_err(&mut self, msg: impl Into<String>) {
        self.push_toast(LogLevel::Error, msg, None, false);
    }

    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.config.theme_mode = match self.config.theme_mode {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        save_app_config(&self.config);
        apply_studio_theme(ctx, self.config.theme_mode);
        let label = match self.config.theme_mode {
            ThemeMode::Dark => "Dark Studio",
            ThemeMode::Light => "Light Studio",
        };
        self.push_toast(
            LogLevel::Info,
            format!("Đã chuyển sang giao diện {}.", label),
            None,
            false,
        );
    }

    pub fn refresh_cached_rules(&mut self) {
        self.cached_rules = self
            .project_root
            .as_ref()
            .and_then(|root| self.config.project_rules.get(&canonical_key(root)).cloned())
            .unwrap_or_default();
        self.folder_exclusion_input = self.cached_rules.excluded_folders.join("\n");
        self.extra_ext_input = self.cached_rules.extra_extensions.join(", ");
    }

    pub fn save_current_rules(&mut self, rules: ProjectRuleConfig) {
        if let Some(root) = &self.project_root {
            let key = canonical_key(root);
            self.config.project_rules.insert(key, rules.clone());
            save_app_config(&self.config);
            self.cached_rules = rules;
        }
    }

    pub fn invalidate_bundle_cache(&mut self) {
        self.bundle_cache_dirty = true;
    }

    pub fn get_or_extract_outline(&mut self, file_idx: usize) -> Option<String> {
        let (rel, abs, ext) = {
            let f = self.files.get(file_idx)?;
            (f.rel_path.clone(), f.abs_path.clone(), f.extension.clone())
        };
        if !is_outline_supported_ext(&ext) {
            return None;
        }
        if let Some(cached) = self.outline_cache.get(&rel) {
            return Some(cached.clone());
        }
        let code = read_file_safely(&abs)?;
        let outline = extract_file_outline(&rel, &code)?;
        self.outline_cache.insert(rel, outline.clone());
        Some(outline)
    }

    pub fn ensure_bundle_cache(&mut self) {
        if !self.bundle_cache_dirty {
            return;
        }
        self.bundle_cache_dirty = false;

        let mut sel_cnt = 0usize;
        let mut sel_bytes = 0u64;
        let mut outline_cnt = 0usize;
        let mut outline_bytes = 0u64;
        let mut max_size = 1u64;
        for f in &self.files {
            if f.selected {
                sel_cnt += 1;
                sel_bytes += f.size;
            } else if f.outline_selected && is_outline_supported_ext(&f.extension) {
                outline_cnt += 1;
                let outline_len = if let Some(cached) = self.outline_cache.get(&f.rel_path) {
                    cached.len() as u64
                } else if let Some(code) = read_file_safely(&f.abs_path) {
                    if let Some(extracted) = extract_file_outline(&f.rel_path, &code) {
                        let len = extracted.len() as u64;
                        self.outline_cache.insert(f.rel_path.clone(), extracted);
                        len
                    } else {
                        0
                    }
                } else {
                    0
                };
                outline_bytes += outline_len;
            }
            if f.size > max_size {
                max_size = f.size;
            }
        }
        self.cached_selected_count = sel_cnt;
        self.cached_selected_bytes = sel_bytes;
        self.cached_outline_count = outline_cnt;
        self.cached_outline_bytes = outline_bytes;
        self.cached_max_file_size = max_size;
        self.cached_ext_counts = collect_extension_counts(&self.files);

        let kw = self.bundle_search.trim().to_lowercase();
        let only_sel = self.only_selected_bundle;
        let mut visible: Vec<usize> = self
            .files
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                (!only_sel || f.selected || f.outline_selected)
                    && (kw.is_empty() || f.rel_path.to_lowercase().contains(&kw))
            })
            .map(|(i, _)| i)
            .collect();

        match self.bundle_sort {
            BundleSort::PathAsc => {
                visible.sort_by(|&a, &b| {
                    self.files[a]
                        .rel_path
                        .to_lowercase()
                        .cmp(&self.files[b].rel_path.to_lowercase())
                });
            }
            BundleSort::SizeDesc => {
                visible.sort_by(|&a, &b| {
                    self.files[b]
                        .size
                        .cmp(&self.files[a].size)
                        .then_with(|| self.files[a].rel_path.cmp(&self.files[b].rel_path))
                });
            }
            BundleSort::SelectedFirst => {
                visible.sort_by(|&a, &b| {
                    self.files[b]
                        .selected
                        .cmp(&self.files[a].selected)
                        .then_with(|| {
                            self.files[a]
                                .rel_path
                                .to_lowercase()
                                .cmp(&self.files[b].rel_path.to_lowercase())
                        })
                });
            }
        }
        self.cached_visible_files = visible;
    }

    pub fn invalidate_tx_diff_cache(&mut self) {
        self.tx_diff_cache_key = None;
        self.tx_diff_lines.clear();
        self.tx_diff_sbs.clear();
        self.tx_diff_hunks.clear();
        self.tx_diff_err = None;
        self.tx_hunk_cursor = 0;
        self.tx_scroll_to_row = None;
    }

    pub fn open_project(&mut self, path: PathBuf, ctx: &egui::Context) {
        if !path.is_dir() {
            self.log_err(format!("Thư mục không tồn tại: {}", path.display()));
            return;
        }
        let path_str = path.to_string_lossy().to_string();
        self.config.recent_projects.retain(|p| p != &path_str);
        self.config.recent_projects.insert(0, path_str);
        self.config.recent_projects.truncate(12);
        save_app_config(&self.config);

        self.project_root = Some(path.clone());
        self.refresh_cached_rules();
        self.files.clear();
        self.outline_cache.clear();
        self.outline_preview_rel = None;
        self.path_selector_cache_key = None;
        self.path_selector_cache = PathQueryMatchResult::default();
        self.bundle_preview_rel = None;
        self.bundle_preview_text.clear();
        self.pasted_blocks.clear();
        self.raw_payload.clear();
        self.restore_items.clear();
        self.selected_patch_idx = None;
        self.diff_popout_idx = None;
        self.tx_selected_file = None;
        self.tx_note_edit_id = None;
        self.invalidate_bundle_cache();
        self.invalidate_tx_diff_cache();

        self.spawn_rescan(ctx, false);
        self.refresh_history();
        self.log_ok(format!("Đã mở dự án: {}", path.display()));
    }

    pub fn spawn_rescan(&mut self, ctx: &egui::Context, preserve_selection: bool) {
        let Some(root) = self.project_root.clone() else {
            return;
        };
        let rules = self.cached_rules.clone();
        let (prev_sel, prev_outline): (
            Option<HashMap<String, bool>>,
            Option<HashMap<String, bool>>,
        ) = if preserve_selection && !self.files.is_empty() {
            (
                Some(
                    self.files
                        .iter()
                        .map(|f| (f.rel_path.to_lowercase(), f.selected))
                        .collect(),
                ),
                Some(
                    self.files
                        .iter()
                        .map(|f| (f.rel_path.to_lowercase(), f.outline_selected))
                        .collect(),
                ),
            )
        } else {
            (None, None)
        };

        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy_label = Some("Đang quét dự án...".into());
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let files = scan_project_files_preserving(
                &root,
                &rules,
                prev_sel.as_ref(),
                prev_outline.as_ref(),
            );
            let _ = tx.send(BgJobResult::ScanDone { root, files, rules });
            ctx_clone.request_repaint();
        });
    }

    pub fn spawn_commit(&mut self, ctx: &egui::Context) {
        let Some(root) = self.project_root.clone() else {
            return;
        };
        let mut items = self.restore_items.clone();
        let note = self.commit_note.clone();
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy_label = Some("Đang ghi thay đổi & tạo mốc...".into());
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let outcome = commit_transaction(&root, &mut items, &note);
            let _ = tx.send(BgJobResult::CommitDone { outcome, items });
            ctx_clone.request_repaint();
        });
    }

    pub fn spawn_rewind(
        &mut self,
        ctx: &egui::Context,
        tx_id: String,
        seq: u64,
        before_target: bool,
        safety_files: Vec<String>,
    ) {
        let Some(root) = self.project_root.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.bg_busy_label = Some(format!("Đang khôi phục mốc #{}...", seq));
        let ctx_clone = ctx.clone();

        std::thread::spawn(move || {
            let safety_path = if !safety_files.is_empty() {
                create_safety_backup_snapshot(&root, &safety_files).ok()
            } else {
                None
            };
            let result = rewind_to_transaction(&root, &tx_id, before_target);
            let _ = tx.send(BgJobResult::RewindDone {
                seq,
                safety_path,
                result,
            });
            ctx_clone.request_repaint();
        });
    }

    fn poll_bg_jobs(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.bg_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(job) => {
                self.bg_rx = None;
                self.bg_busy_label = None;
                match job {
                    BgJobResult::ScanDone { root, files, rules } => {
                        if self.project_root.as_ref() == Some(&root) {
                            let count = files.len();
                            self.files = files;
                            self.cached_rules = rules;
                            self.outline_cache.clear();
                            self.path_selector_cache_key = None;
                            self.invalidate_bundle_cache();
                            self.log_info(format!("Đã quét xong {} file trong dự án.", count));
                        }
                    }
                    BgJobResult::CommitDone { outcome, items } => {
                        self.restore_items = items;
                        for e in &outcome.errors {
                            self.log_err(e.clone());
                        }
                        if let Some(mf) = outcome.manifest {
                            self.log_ok(format!(
                                "Đã lưu Lần #{}: {} ({} file).",
                                mf.sequence_number, mf.summary, outcome.committed_count
                            ));
                            self.commit_note.clear();
                            if outcome.errors.is_empty() {
                                self.pasted_blocks.clear();
                                self.raw_payload.clear();
                                self.restore_items.clear();
                                self.selected_patch_idx = None;
                                self.diff_popout_idx = None;
                            }
                            self.refresh_history();
                            self.spawn_rescan(ctx, true);
                        }
                    }
                    BgJobResult::RewindDone {
                        seq,
                        safety_path,
                        result,
                    } => match result {
                        Ok((undone, restored, deleted)) => {
                            let extra = safety_path
                                .map(|p| format!(" (Đã sao lưu an toàn tại {})", p))
                                .unwrap_or_default();
                            self.log_ok(format!(
                                "Khôi phục Lần #{} xong: hoàn tác {} mốc, {} file khôi phục, {} file xóa.{}",
                                seq, undone, restored, deleted, extra
                            ));
                            self.refresh_history();
                            self.invalidate_tx_diff_cache();
                            self.spawn_rescan(ctx, true);
                        }
                        Err(e) => self.log_err(format!("Lỗi khôi phục Lần #{}: {}", seq, e)),
                    },
                }
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.bg_rx = None;
                self.bg_busy_label = None;
            }
        }
    }

    pub fn refresh_history(&mut self) {
        if let Some(root) = &self.project_root {
            self.transactions = list_transactions(root);
            if self.transactions.is_empty() {
                self.selected_tx_idx = None;
                self.tx_selected_file = None;
            } else {
                let idx = self
                    .selected_tx_idx
                    .filter(|&i| i < self.transactions.len())
                    .unwrap_or(0);
                self.selected_tx_idx = Some(idx);
                let keep_file = self.tx_selected_file.as_ref().is_some_and(|rel| {
                    self.transactions[idx]
                        .files
                        .iter()
                        .any(|f| &f.rel_path == rel)
                });
                if !keep_file {
                    self.tx_selected_file = self.transactions[idx]
                        .files
                        .first()
                        .map(|f| f.rel_path.clone());
                }
            }
        } else {
            self.transactions.clear();
            self.selected_tx_idx = None;
            self.tx_selected_file = None;
        }
        self.invalidate_tx_diff_cache();
    }

    pub fn open_wwtxt_folder(&mut self) {
        let Some(root) = &self.project_root else {
            return;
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
        if let Err(e) = res {
            self.log_err(format!("Không thể mở thư mục WWtxt: {}", e));
        }
    }

    pub fn copy_to_clipboard(&mut self, text: &str, ok_msg: &str) {
        match arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string())) {
            Ok(()) => self.log_ok(ok_msg),
            Err(e) => self.log_err(format!("Lỗi ghi Clipboard: {}", e)),
        }
    }

    pub fn read_from_clipboard(&mut self) -> Option<String> {
        match arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
            Ok(txt) if !txt.trim().is_empty() => Some(txt),
            Ok(_) => {
                self.log_warn("Clipboard đang trống.");
                None
            }
            Err(e) => {
                self.log_err(format!("Không đọc được Clipboard: {}", e));
                None
            }
        }
    }

    pub fn copy_active_prompt(&mut self) {
        let (prompt, msg) = match self.prompt_template {
            PromptTemplate::StandardV4 => (
                build_v4_prompt_text(false),
                "Đã copy Prompt chuẩn SmartPatch V4.0 vào Clipboard.",
            ),
            PromptTemplate::ExplainAndPatch => (
                build_v4_prompt_text(true),
                "Đã copy Prompt Học Tập (Explain & Patch V4.0) vào Clipboard.",
            ),
        };
        self.copy_to_clipboard(&prompt, msg);
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.project_root.is_none() {
            return;
        }
        let wants_kb = ctx.wants_keyboard_input();
        let (f5, paste_new, paste_append, plain_ctrl_v) = ctx.input(|i| {
            let f5 = i.key_pressed(egui::Key::F5);
            let paste_new = i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::V);
            let paste_append = i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(egui::Key::A);
            let plain_ctrl_v =
                !wants_kb && i.modifiers.ctrl && !i.modifiers.shift && i.key_pressed(egui::Key::V);
            (f5, paste_new, paste_append, plain_ctrl_v)
        });

        if f5 {
            self.spawn_rescan(ctx, true);
            self.refresh_history();
        } else if paste_new {
            self.active_tab = ActiveTab::Patch;
            tab_patch::paste_new_block(self);
        } else if paste_append {
            self.active_tab = ActiveTab::Patch;
            tab_patch::append_next_block(self);
        } else if plain_ctrl_v && self.active_tab == ActiveTab::Patch && !self.show_raw_drawer {
            if self.pasted_blocks.is_empty() {
                tab_patch::paste_new_block(self);
            } else {
                tab_patch::append_next_block(self);
            }
        }
    }

    fn render_segmented_tab(
        &mut self,
        ui: &mut egui::Ui,
        p: &StudioPalette,
        tab: ActiveTab,
        title: &str,
        badge: &str,
        badge_fg: egui::Color32,
        badge_bg: egui::Color32,
    ) {
        let active = self.active_tab == tab;
        let t = ui
            .ctx()
            .animate_bool(egui::Id::new(("nav_tab_anim", title)), active);
        let fill = if active {
            p.accent_bg
        } else if t > 0.05 {
            p.bg_elevated
        } else {
            egui::Color32::TRANSPARENT
        };

        let resp = egui::Frame::default()
            .fill(fill)
            .stroke(egui::Stroke::new(
                if active { 1.2_f32 } else { 0.0_f32 },
                p.accent,
            ))
            .rounding(egui::Rounding::same(8.0))
            .inner_margin(egui::Margin::symmetric(10.0, 5.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new(title)
                            .strong()
                            .color(if active { p.accent } else { p.text_secondary }),
                    );
                    status_pill(ui, badge, badge_fg, badge_bg);
                });
            })
            .response
            .interact(egui::Sense::click());

        if resp.clicked() {
            self.active_tab = tab;
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }

    fn render_toasts(&mut self, ctx: &egui::Context, p: &StudioPalette) {
        let now = self.last_ui_time;
        self.toasts.retain(|t| now - t.created_at < 5.0);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(200));

        let mut dismiss_id: Option<u64> = None;
        let mut trigger_wwtxt = false;

        egui::Area::new(egui::Id::new("studio_floating_toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    for toast in &self.toasts {
                        let fg = log_level_color(toast.level, p);
                        let bg = log_level_bg(toast.level, p);
                        egui::Frame::default()
                            .fill(p.bg_panel)
                            .stroke(egui::Stroke::new(1.2_f32, fg.gamma_multiply(0.65)))
                            .rounding(egui::Rounding::same(10.0))
                            .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                            .show(ui, |ui| {
                                ui.set_max_width(420.0);
                                ui.horizontal(|ui| {
                                    let tag = match toast.level {
                                        LogLevel::Success => "OK",
                                        LogLevel::Warning => "LƯU Ý",
                                        LogLevel::Error => "LỖI",
                                        LogLevel::Info => "INFO",
                                    };
                                    status_pill(ui, tag, fg, bg);
                                    ui.label(
                                        egui::RichText::new(&toast.message)
                                            .small()
                                            .color(p.text_primary),
                                    );
                                    if let Some(lbl) = &toast.action_label {
                                        if ui.small_button(lbl).clicked() && toast.action_open_wwtxt
                                        {
                                            trigger_wwtxt = true;
                                            dismiss_id = Some(toast.id);
                                        }
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("×")
                                                    .small()
                                                    .color(p.text_muted),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        dismiss_id = Some(toast.id);
                                    }
                                });
                            });
                        ui.add_space(6.0);
                    }
                });
            });

        if let Some(id) = dismiss_id {
            self.toasts.retain(|t| t.id != id);
        }
        if trigger_wwtxt {
            self.open_wwtxt_folder();
        }
    }

    fn render_welcome_dashboard(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, p: &StudioPalette) {
        let mut pick_recent: Option<PathBuf> = None;
        let mut open_dialog = false;

        egui::ScrollArea::vertical()
            .id_salt("welcome_scroll")
            .show(ui, |ui| {
                ui.add_space(36.0);
                ui.vertical_centered(|ui| {
                    status_pill(ui, "SMARTPATCH STUDIO • V4.0", p.accent, p.accent_bg);
                    ui.add_space(12.0);
                    ui.label(
                        egui::RichText::new("Học & Xây Dựng Dự Án Cùng AI Thật Nhẹ Nhàng")
                            .size(25.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(
                            "3 bước đơn giản mỗi ngày: Gom ngữ cảnh sạch → Dán & Review Diff mượt mà → Lưu mốc #N an toàn.",
                        )
                        .color(p.text_secondary),
                    );
                    ui.add_space(20.0);
                    if ui
                        .add(cta_button("Mở Thư Mục Dự Án...", true, p.accent, p))
                        .clicked()
                    {
                        open_dialog = true;
                    }
                });

                ui.add_space(28.0);
                ui.columns(3, |cols| {
                    card_frame(p).show(&mut cols[0], |ui| {
                        status_pill(ui, "1. GOM NGỮ CẢNH", p.accent, p.accent_bg);
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Cây thư mục chuẩn Electron / React").strong());
                        ui.label(
                            egui::RichText::new(
                                "Tự lọc .gitignore, tránh file JSON khổng lồ làm tràn token, xem trước code ngay bên cạnh.",
                            )
                            .small()
                            .color(p.text_muted),
                        );
                    });
                    card_frame(p).show(&mut cols[1], |ui| {
                        status_pill(ui, "2. DÁN & REVIEW", p.success, p.success_bg);
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("Diff siêu mượt & bật/tắt từng block").strong());
                        ui.label(
                            egui::RichText::new(
                                "Hỗ trợ Unified / Side-by-Side, nhảy nhanh giữa các hunk và tạo AI Fix Prompt trong 1 click.",
                            )
                            .small()
                            .color(p.text_muted),
                        );
                    });
                    card_frame(p).show(&mut cols[2], |ui| {
                        status_pill(ui, "3. MỐC LỊCH SỬ", p.teal, p.teal_bg);
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new("An tâm thử nghiệm, quay ngược #N").strong());
                        ui.label(
                            egui::RichText::new(
                                "Tự cảnh báo khi đĩa có chỉnh sửa ngoài, sao lưu an toàn trước khi khôi phục và so sánh trực tiếp với đĩa.",
                            )
                            .small()
                            .color(p.text_muted),
                        );
                    });
                });

                if !self.config.recent_projects.is_empty() {
                    ui.add_space(26.0);
                    ui.label(
                        egui::RichText::new("Mở Nhanh Dự Án Gần Đây")
                            .strong()
                            .size(15.0)
                            .color(p.text_primary),
                    );
                    ui.add_space(8.0);

                    for raw_path in self.config.recent_projects.clone() {
                        let path = PathBuf::from(&raw_path);
                        let exists = path.is_dir();
                        let name = path
                            .file_name()
                            .map(|s| s.to_string_lossy().to_string())
                            .unwrap_or_else(|| raw_path.clone());

                        let resp = card_frame(p)
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.vertical(|ui| {
                                        ui.label(
                                            egui::RichText::new(&name).strong().color(if exists {
                                                p.text_primary
                                            } else {
                                                p.text_muted
                                            }),
                                        );
                                        ui.label(
                                            egui::RichText::new(&raw_path)
                                                .small()
                                                .monospace()
                                                .color(p.text_muted),
                                        );
                                    });
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if exists {
                                                status_pill(ui, "Mở ngay", p.accent, p.accent_bg);
                                            } else {
                                                status_pill(ui, "Không tồn tại", p.danger, p.danger_bg);
                                            }
                                        },
                                    );
                                });
                            })
                            .response
                            .interact(egui::Sense::click());

                        if exists && resp.clicked() {
                            pick_recent = Some(path);
                        }
                        if exists && resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.add_space(4.0);
                    }
                }
            });

        if open_dialog {
            if let Some(dir) = rfd::FileDialog::new()
                .set_title("Chọn thư mục gốc dự án")
                .pick_folder()
            {
                self.open_project(dir, ctx);
            }
        } else if let Some(p_dir) = pick_recent {
            self.open_project(p_dir, ctx);
        }
    }
}

impl eframe::App for SmartPatchApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.last_ui_time = ctx.input(|i| i.time);
        self.poll_bg_jobs(ctx);
        self.handle_shortcuts(ctx);
        let p = StudioPalette::for_mode(self.config.theme_mode);

        // Minimal Single-Row Top Header
        egui::TopBottomPanel::top("top_studio_bar")
            .frame(
                egui::Frame::default()
                    .fill(p.bg_panel)
                    .stroke(egui::Stroke::new(1.0_f32, p.border_soft))
                    .inner_margin(egui::Margin::symmetric(14.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    // Left: Brand + Project Switcher Popover + Session Progress Pill
                    status_pill(ui, "SmartPatch", p.accent, p.accent_bg);

                    let proj_name = self
                        .project_root
                        .as_ref()
                        .and_then(|pr| pr.file_name())
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| "Chọn dự án...".into());

                    let mut pick_recent: Option<PathBuf> = None;
                    let mut open_folder_dialog = false;

                    ui.menu_button(
                        egui::RichText::new(format!("{} ▾", proj_name))
                            .strong()
                            .color(p.text_primary),
                        |ui| {
                            if ui.button("Mở thư mục dự án mới...").clicked() {
                                open_folder_dialog = true;
                                ui.close_menu();
                            }
                            if !self.config.recent_projects.is_empty() {
                                ui.separator();
                                ui.label(
                                    egui::RichText::new("Dự án gần đây")
                                        .small()
                                        .color(p.text_muted),
                                );
                                for r in &self.config.recent_projects {
                                    let short = PathBuf::from(r)
                                        .file_name()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_else(|| r.clone());
                                    if ui
                                        .button(format!("{}  ({})", short, r))
                                        .clicked()
                                    {
                                        pick_recent = Some(PathBuf::from(r));
                                        ui.close_menu();
                                    }
                                }
                            }
                        },
                    );

                    if open_folder_dialog {
                        if let Some(dir) = rfd::FileDialog::new()
                            .set_title("Chọn thư mục gốc dự án")
                            .pick_folder()
                        {
                            self.open_project(dir, ctx);
                        }
                    } else if let Some(path) = pick_recent {
                        self.open_project(path, ctx);
                    }

                    if let Some(busy) = &self.bg_busy_label {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(egui::RichText::new(busy).small().color(p.accent));
                    } else if self.project_root.is_some() {
                        let latest_seq = self
                            .transactions
                            .first()
                            .map(|t| t.sequence_number)
                            .unwrap_or(0);
                        status_pill(
                            ui,
                            &format!("Mốc #{}", latest_seq),
                            p.success,
                            p.success_bg,
                        );
                    }

                    ui.separator();

                    // Center: 3-Step Segmented Navigation
                    self.ensure_bundle_cache();
                    let bundle_badge =
                        format!("{}/{}", self.cached_selected_count, self.files.len());

                    let failed_cnt = self
                        .restore_items
                        .iter()
                        .filter(|i| i.status.is_failed())
                        .count();
                    let (patch_fg, patch_bg) = if failed_cnt > 0 {
                        (p.danger, p.danger_bg)
                    } else if !self.restore_items.is_empty() {
                        (p.success, p.success_bg)
                    } else {
                        (p.text_muted, p.bg_elevated)
                    };
                    let patch_badge = if failed_cnt > 0 {
                        format!("{} • {} lỗi", self.restore_items.len(), failed_cnt)
                    } else {
                        format!("{}", self.restore_items.len())
                    };
                    let restore_badge = format!("{}", self.transactions.len());

                    egui::Frame::default()
                        .fill(p.bg_canvas)
                        .stroke(egui::Stroke::new(1.0_f32, p.border_soft))
                        .rounding(egui::Rounding::same(10.0))
                        .inner_margin(egui::Margin::symmetric(4.0, 2.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                self.render_segmented_tab(
                                    ui,
                                    &p,
                                    ActiveTab::Bundle,
                                    "1. Gom Ngữ Cảnh",
                                    &bundle_badge,
                                    p.accent,
                                    p.accent_bg,
                                );
                                self.render_segmented_tab(
                                    ui,
                                    &p,
                                    ActiveTab::Patch,
                                    "2. Dán & Review",
                                    &patch_badge,
                                    patch_fg,
                                    patch_bg,
                                );
                                self.render_segmented_tab(
                                    ui,
                                    &p,
                                    ActiveTab::Restore,
                                    "3. Mốc Lịch Sử",
                                    &restore_badge,
                                    p.teal,
                                    p.teal_bg,
                                );
                            });
                        });

                    // Right: Compact Utility Group
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_lbl = match self.config.theme_mode {
                            ThemeMode::Dark => "Sáng",
                            ThemeMode::Light => "Tối",
                        };
                        if ui
                            .button(theme_lbl)
                            .on_hover_text("Đổi giao diện Sáng / Tối")
                            .clicked()
                        {
                            self.toggle_theme(ctx);
                        }

                        let log_lbl = format!("Nhật ký ({})", self.logs.len());
                        if ui
                            .selectable_label(self.show_activity_drawer, log_lbl)
                            .clicked()
                        {
                            self.show_activity_drawer = !self.show_activity_drawer;
                        }

                        if ui
                            .add_enabled(self.project_root.is_some(), egui::Button::new("F5"))
                            .on_hover_text("Quét lại dự án & lịch sử (F5)")
                            .clicked()
                        {
                            self.spawn_rescan(ctx, true);
                            self.refresh_history();
                        }

                        ui.menu_button(
                            egui::RichText::new("Prompt ▾").strong().color(p.accent),
                            |ui| {
                                if ui
                                    .selectable_label(
                                        self.prompt_template == PromptTemplate::StandardV4,
                                        "Copy Prompt V4.0 Chuẩn",
                                    )
                                    .clicked()
                                {
                                    self.prompt_template = PromptTemplate::StandardV4;
                                    self.copy_active_prompt();
                                    ui.close_menu();
                                }
                                if ui
                                    .selectable_label(
                                        self.prompt_template == PromptTemplate::ExplainAndPatch,
                                        "Copy Prompt Học Tập (Explain & Patch)",
                                    )
                                    .clicked()
                                {
                                    self.prompt_template = PromptTemplate::ExplainAndPatch;
                                    self.copy_active_prompt();
                                    ui.close_menu();
                                }
                            },
                        );
                    });
                });
            });

        // Optional Toggleable Activity Drawer (Hidden by Default)
        if self.show_activity_drawer {
            egui::TopBottomPanel::bottom("activity_drawer_panel")
                .resizable(true)
                .default_height(145.0)
                .min_height(90.0)
                .frame(
                    egui::Frame::default()
                        .fill(p.bg_panel)
                        .stroke(egui::Stroke::new(1.0_f32, p.border_soft))
                        .inner_margin(egui::Margin::symmetric(12.0, 8.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!("Nhật ký hoạt động ({})", self.logs.len()))
                                .strong()
                                .color(p.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Đóng").clicked() {
                                self.show_activity_drawer = false;
                            }
                            if ui.small_button("Xóa sạch").clicked() {
                                self.logs.clear();
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .id_salt("activity_drawer_scroll")
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for entry in &self.logs {
                                let clr = log_level_color(entry.level, &p);
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!("[{}]", entry.timestamp))
                                            .monospace()
                                            .small()
                                            .color(p.text_muted),
                                    );
                                    ui.label(
                                        egui::RichText::new(&entry.message)
                                            .monospace()
                                            .small()
                                            .color(clr),
                                    );
                                });
                            }
                        });
                });
        }

        // Main Workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(p.bg_canvas)
                    .inner_margin(egui::Margin::symmetric(14.0, 12.0)),
            )
            .show(ctx, |ui| {
                if self.project_root.is_none() {
                    self.render_welcome_dashboard(ctx, ui, &p);
                    return;
                }

                match self.active_tab {
                    ActiveTab::Bundle => tab_bundle::render(self, ctx, ui, &p),
                    ActiveTab::Patch => tab_patch::render(self, ctx, ui, &p),
                    ActiveTab::Restore => tab_restore::render(self, ctx, ui, &p),
                }
            });

        self.render_toasts(ctx, &p);
    }
}

fn configure_vietnamese_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let prop_candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    ];
    for path in prop_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("sys_proportional".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "sys_proportional".to_owned());
            break;
        }
    }

    let mono_candidates = [
        r"C:\Windows\Fonts\consola.ttf",
        r"C:\Windows\Fonts\cour.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
    ];
    for path in mono_candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("sys_mono".to_owned(), egui::FontData::from_owned(bytes));
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .insert(0, "sys_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

fn build_v4_prompt_text(learning_mode: bool) -> String {
    let learning_note = if learning_mode {
        "CHẾ ĐỘ HỌC TẬP (EXPLAIN & PATCH):\n\
        - Trước khối code plaintext, hãy giải thích ngắn gọn (3-5 gạch đầu dòng bằng tiếng Việt dễ hiểu) TẠI SAO thay đổi này giải quyết được vấn đề và kiến trúc/tư duy đằng sau nó.\n\
        - Tuyệt đối KHÔNG đặt lời giải thích vào bên trong khối code plaintext chứa thẻ WW.\n\n"
    } else {
        ""
    };

    format!(
        "# ELITE SMARTPATCH SOFTWARE ENGINEER (V4.0 - ZERO FUZZY MATCH EDITION)\n\n\
        {learning}\
        QUY TẮC BẮT BUỘC:\n\
        1. Không bao giờ rút gọn mã nguồn bằng placeholder (cấm `// ... existing code ...`, `TODO`, `rest unchanged`).\n\
        2. Dùng đúng đường dẫn tương đối chính xác từ thư mục gốc dự án (dùng dấu `/`, không thêm dấu `/` đầu).\n\
        3. Ưu tiên SMART PATCH cho chỉnh sửa cục bộ; chỉ dùng FULL FILE khi tạo file mới hoặc viết lại >70% file.\n\
        4. Phần SEARCH phải khớp 100% nguyên bản (cả thụt lề, dòng trống, dấu câu) và kèm 2-3 dòng ngữ cảnh duy nhất để tránh mơ hồ.\n\
        5. Đặt toàn bộ thẻ giao thức trong khối code plaintext sạch.\n\n\
        FULL FILE:\n\
        {ts} exact/relative/path.ext@@\n\
        [toàn bộ mã nguồn từ dòng đầu đến dòng cuối]\n\
        {te} exact/relative/path.ext@@\n\n\
        SMART PATCH:\n\
        {tp} exact/relative/path.ext@@\n\
        {ms}\n\
        [đoạn code gốc chính xác tuyệt đối kèm ngữ cảnh]\n\
        ====\n\
        [đoạn code thay thế đầy đủ]\n\
        {mr}\n",
        learning = learning_note,
        ts = TAG_START,
        te = TAG_END,
        tp = TAG_PATCH,
        ms = MARKER_SEARCH,
        mr = MARKER_REPLACE,
    )
}

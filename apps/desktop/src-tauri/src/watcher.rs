use notify::{ErrorKind, EventKind, RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{new_debouncer, DebounceEventResult, Debouncer, RecommendedCache};
use serde::Serialize;
use smartpatch_core::encoding::read_file_safely;
use smartpatch_core::history::compute_text_sha256;
use smartpatch_core::models::PatchStatus;
use smartpatch_core::scanner::{is_sensitive_filename, list_non_ignored_dirs, DEFAULT_EXCLUDED_DIRS};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::state::{AppState, WatcherStatus};

pub const EVENT_STALE_DETECTED: &str = "smartpatch://stale-detected";
pub const EVENT_TREE_UPDATED: &str = "smartpatch://tree-updated";

#[derive(Debug, Clone, Serialize)]
pub struct StaleDetectedPayload {
    pub stale_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeUpdatedPayload {
    pub changed_paths: Vec<String>,
    pub rescan_required: bool,
}

pub struct LiveWatcher {
    _debouncer: Arc<Mutex<Debouncer<RecommendedWatcher, RecommendedCache>>>,
}

fn is_ignored_dir_path(project_root: &Path, dir: &Path) -> bool {
    let Ok(rel) = dir.strip_prefix(project_root) else {
        return true;
    };
    for comp in rel.components() {
        let name = comp.as_os_str().to_string_lossy();
        if DEFAULT_EXCLUDED_DIRS.contains(&name.as_ref()) || name.starts_with("Backup_") {
            return true;
        }
    }
    false
}

pub fn start_project_watcher(
    app: AppHandle,
    project_root: PathBuf,
    respect_gitignore: bool,
) -> (Option<LiveWatcher>, WatcherStatus) {
    let dirs = list_non_ignored_dirs(&project_root, respect_gitignore);
    let watched_set: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
    let debouncer_slot: Arc<Mutex<Option<Arc<Mutex<Debouncer<RecommendedWatcher, RecommendedCache>>>>>> =
        Arc::new(Mutex::new(None));

    let app_cb = app.clone();
    let root_cb = project_root.clone();
    let watched_cb = watched_set.clone();
    let slot_cb = debouncer_slot.clone();

    let debouncer_res = new_debouncer(
        Duration::from_millis(300),
        None,
        move |res: DebounceEventResult| {
            handle_debounced_events(&app_cb, &root_cb, &watched_cb, &slot_cb, res);
        },
    );

    let debouncer = match debouncer_res {
        Ok(d) => Arc::new(Mutex::new(d)),
        Err(e) => {
            return (
                None,
                WatcherStatus {
                    active: false,
                    degraded: true,
                    watched_dirs: 0,
                    message: Some(format!("Watcher unavailable ({}); using focus rescan.", e)),
                },
            );
        }
    };

    if let Ok(mut guard) = debouncer_slot.lock() {
        *guard = Some(debouncer.clone());
    }

    let mut count = 0usize;
    let mut degraded = false;
    let mut degraded_msg: Option<String> = None;

    if let Ok(mut d) = debouncer.lock() {
        for dir in dirs {
            match d.watch(&dir, RecursiveMode::NonRecursive) {
                Ok(()) => {
                    count += 1;
                    if let Ok(mut ws) = watched_set.lock() {
                        ws.insert(dir);
                    }
                }
                Err(e) => {
                    if matches!(e.kind, ErrorKind::MaxFilesWatch) {
                        degraded = true;
                        degraded_msg = Some(
                            "inotify watch limit reached (increase fs.inotify.max_user_watches). Falling back to focus rescan."
                                .to_string(),
                        );
                        break;
                    }
                }
            }
        }
    }

    let status = WatcherStatus {
        active: !degraded && count > 0,
        degraded,
        watched_dirs: count,
        message: degraded_msg,
    };

    (
        Some(LiveWatcher {
            _debouncer: debouncer,
        }),
        status,
    )
}

fn handle_debounced_events(
    app: &AppHandle,
    project_root: &Path,
    watched_set: &Arc<Mutex<HashSet<PathBuf>>>,
    debouncer_slot: &Arc<Mutex<Option<Arc<Mutex<Debouncer<RecommendedWatcher, RecommendedCache>>>>>>,
    res: DebounceEventResult,
) {
    let mut changed_rel_paths: HashSet<String> = HashSet::new();
    let mut rescan_required = false;

    match res {
        Ok(events) => {
            for ev in events {
                if ev.event.need_rescan() {
                    rescan_required = true;
                }
                let is_relevant = matches!(
                    ev.event.kind,
                    EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                );
                if !is_relevant {
                    continue;
                }

                for path in &ev.event.paths {
                    if is_ignored_dir_path(project_root, path) {
                        continue;
                    }

                    // Dynamically register newly created source directories
                    if path.is_dir() {
                        let already = watched_set
                            .lock()
                            .map(|ws| ws.contains(path))
                            .unwrap_or(true);
                        if !already {
                            if let Ok(slot) = debouncer_slot.lock() {
                                if let Some(deb) = slot.as_ref() {
                                    if let Ok(mut d) = deb.lock() {
                                        if d.watch(path, RecursiveMode::NonRecursive).is_ok() {
                                            if let Ok(mut ws) = watched_set.lock() {
                                                ws.insert(path.clone());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        rescan_required = true;
                        continue;
                    }

                    if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                        if is_sensitive_filename(fname) {
                            continue;
                        }
                    }

                    if let Ok(rel) = path.strip_prefix(project_root) {
                        let rel_s = rel.to_string_lossy().replace('\\', "/");
                        changed_rel_paths.insert(rel_s);
                    }
                }
            }
        }
        Err(_) => {
            rescan_required = true;
        }
    }

    if changed_rel_paths.is_empty() && !rescan_required {
        return;
    }

    let state = app.state::<AppState>();
    let mut stale_paths: Vec<String> = Vec::new();
    let mut external_changed: Vec<String> = Vec::new();

    if let Ok(mut inner) = state.inner.lock() {
        for rel in &changed_rel_paths {
            let abs = project_root.join(rel);
            let disk_sha = if abs.is_file() {
                read_file_safely(&abs)
                    .map(|t| compute_text_sha256(&t))
                    .unwrap_or_default()
            } else {
                String::new()
            };

            if inner.is_suppressed_write(rel, &disk_sha) {
                continue;
            }
            external_changed.push(rel.clone());

            for item in &mut inner.restore_items {
                if item.rel_path.eq_ignore_ascii_case(rel)
                    && item.status != PatchStatus::StaleSource
                {
                    if disk_sha != item.source_sha256 {
                        item.status = PatchStatus::StaleSource;
                        item.selected = false;
                        item.note =
                            "File changed externally on disk — click Refresh / Rescan to update."
                                .to_string();
                        stale_paths.push(item.rel_path.clone());
                    }
                }
            }
        }
    }

    if !stale_paths.is_empty() {
        let _ = app.emit(
            EVENT_STALE_DETECTED,
            StaleDetectedPayload { stale_paths },
        );
    }
    if !external_changed.is_empty() || rescan_required {
        let _ = app.emit(
            EVENT_TREE_UPDATED,
            TreeUpdatedPayload {
                changed_paths: external_changed,
                rescan_required,
            },
        );
    }
}

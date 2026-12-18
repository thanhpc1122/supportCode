use smartpatch_core::config::load_app_config;
use smartpatch_core::models::{
    AppConfig, FileEntry, ProjectProfile, RestoreItem, TransactionManifest,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::watcher::LiveWatcher;

#[derive(Debug, Clone)]
pub struct SelfWriteEntry {
    pub expected_sha256: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct WatcherStatus {
    pub active: bool,
    pub degraded: bool,
    pub watched_dirs: usize,
    pub message: Option<String>,
}

impl Default for WatcherStatus {
    fn default() -> Self {
        Self {
            active: false,
            degraded: false,
            watched_dirs: 0,
            message: None,
        }
    }
}

pub struct WorkspaceInner {
    pub project_root: Option<PathBuf>,
    pub config: AppConfig,
    pub files: Vec<FileEntry>,
    pub profile: ProjectProfile,
    pub pasted_blocks: Vec<String>,
    pub restore_items: Vec<RestoreItem>,
    pub transactions: Vec<TransactionManifest>,
    pub suppressed_writes: HashMap<String, SelfWriteEntry>,
    pub watcher: Option<LiveWatcher>,
    pub watcher_status: WatcherStatus,
}

impl WorkspaceInner {
    pub fn new() -> Self {
        Self {
            project_root: None,
            config: load_app_config(),
            files: Vec::new(),
            profile: ProjectProfile::default(),
            pasted_blocks: Vec::new(),
            restore_items: Vec::new(),
            transactions: Vec::new(),
            suppressed_writes: HashMap::new(),
            watcher: None,
            watcher_status: WatcherStatus::default(),
        }
    }

    pub fn register_self_writes(&mut self, writes: &[(String, String)]) {
        let now = Instant::now();
        let expires_at = now + Duration::from_secs(2);
        self.suppressed_writes.retain(|_, v| v.expires_at > now);
        for (rel, sha) in writes {
            self.suppressed_writes.insert(
                rel.to_lowercase(),
                SelfWriteEntry {
                    expected_sha256: sha.clone(),
                    expires_at,
                },
            );
        }
    }

    pub fn register_self_paths(&mut self, rel_paths: &[String]) {
        let now = Instant::now();
        let expires_at = now + Duration::from_secs(3);
        self.suppressed_writes.retain(|_, v| v.expires_at > now);
        for rel in rel_paths {
            self.suppressed_writes.insert(
                rel.to_lowercase(),
                SelfWriteEntry {
                    expected_sha256: "*".to_string(),
                    expires_at,
                },
            );
        }
    }

    pub fn is_suppressed_write(&mut self, rel_path: &str, disk_sha256: &str) -> bool {
        let now = Instant::now();
        self.suppressed_writes.retain(|_, v| v.expires_at > now);
        let key = rel_path.to_lowercase();
        if let Some(entry) = self.suppressed_writes.get(&key) {
            if (entry.expected_sha256 == "*" || entry.expected_sha256 == disk_sha256)
                && entry.expires_at > now
            {
                return true;
            }
        }
        false
    }
}

pub struct AppState {
    pub inner: Mutex<WorkspaceInner>,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(WorkspaceInner::new()),
        }
    }
}

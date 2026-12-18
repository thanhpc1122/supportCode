use directories::ProjectDirs;
use std::fs;
use std::path::{Path, PathBuf};

use crate::models::AppConfig;

#[derive(Debug, Clone)]
pub struct ConfigPaths {
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub webview_dir: Option<PathBuf>,
    pub is_portable: bool,
}

pub fn portable_root_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    if exe_dir.join("portable.flag").is_file() {
        Some(exe_dir.to_path_buf())
    } else {
        None
    }
}

pub fn is_portable_mode() -> bool {
    portable_root_dir().is_some()
}

pub fn resolve_config_paths() -> ConfigPaths {
    if let Some(root) = portable_root_dir() {
        let data_dir = root.join("data");
        return ConfigPaths {
            config_file: data_dir.join("config.json"),
            webview_dir: Some(data_dir.join("webview2")),
            data_dir,
            is_portable: true,
        };
    }

    if let Some(proj_dirs) = ProjectDirs::from("dev", "smartpatch", "smartpatch") {
        let cfg_dir = proj_dirs.config_dir().to_path_buf();
        let data_dir = proj_dirs.data_local_dir().to_path_buf();
        return ConfigPaths {
            config_file: cfg_dir.join("config.json"),
            data_dir,
            webview_dir: None,
            is_portable: false,
        };
    }

    let fallback = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    ConfigPaths {
        config_file: fallback.join(".smartpatch_config.json"),
        data_dir: fallback,
        webview_dir: None,
        is_portable: false,
    }
}

fn legacy_config_path() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().join(".smartpatch_rs_config.json"))
}

pub fn canonical_project_path(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn canonical_key(path: &Path) -> String {
    let canon = canonical_project_path(path);
    let s = canon.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

pub fn migrate_legacy_config_if_needed(paths: &ConfigPaths) {
    if paths.is_portable || paths.config_file.is_file() {
        return;
    }
    let Some(legacy) = legacy_config_path() else {
        return;
    };
    if !legacy.is_file() {
        return;
    }
    if let Ok(raw) = fs::read_to_string(&legacy) {
        if serde_json::from_str::<AppConfig>(&raw).is_ok() {
            if let Some(parent) = paths.config_file.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(&paths.config_file, raw);
        }
    }
}

pub fn load_app_config() -> AppConfig {
    let paths = resolve_config_paths();
    migrate_legacy_config_if_needed(&paths);
    fs::read_to_string(&paths.config_file)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_app_config(cfg: &AppConfig) {
    let paths = resolve_config_paths();
    if let Some(parent) = paths.config_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(&paths.config_file, json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_canonical_key_strips_unc_and_normalizes_slashes() {
        let dir = tempdir().unwrap();
        let k = canonical_key(dir.path());
        assert!(!k.starts_with(r"\\?\"));
        assert!(!k.contains('\\'));
    }
}

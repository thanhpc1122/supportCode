pub mod bundler;
pub mod clipboard;
pub mod config;
pub mod detector;
pub mod encoding;
pub mod fuzzy_locator;
pub mod healer;
pub mod history;
pub mod models;
pub mod patch_engine;
pub mod relations;
pub mod scanner;
pub mod secrets;
pub mod skeleton;
pub mod visual_bundler;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),
    #[error("Unsafe or invalid path: {0}")]
    UnsafePath(String),
    #[error("Transaction lock timeout: {0}")]
    LockTimeout(String),
    #[error("Not found: {0}")]
    NotFound(String),
    #[error("{0}")]
    Message(String),
}

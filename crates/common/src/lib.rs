//! Shared utilities for `rmux`: user configuration, runtime paths, and file logging.
//!
//! This crate intentionally excludes UI (`ratatui`, `crossterm`), PTY (`portable-pty`, `vt100`),
//! and networking (`tokio::net`) dependencies to keep `protocol` and `core` pure.

pub mod config;
pub mod logging;
pub mod paths;

pub use config::{AppConfig, ConfigError, IconMode, KeybindingsConfig, ThemeMode};
pub use logging::{init_file_logging, init_file_logging_at, LogGuard, LoggingError};
pub use paths::{resolve_config_path, resolve_log_path, resolve_runtime_dir, resolve_socket_path};

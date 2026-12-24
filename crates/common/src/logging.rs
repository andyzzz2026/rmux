//! Safe file-based `tracing` initialization for `rmux`.
//!
//! Never writes to stdout or stderr, preventing corruption of the raw-mode TUI
//! or SSH pipes when running as a background daemon.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use thiserror::Error;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::EnvFilter;

use crate::paths::resolve_log_path;

/// Errors that can occur when initializing file logging.
#[derive(Debug, Error)]
pub enum LoggingError {
    #[error("failed to create log directory {path}: {source}")]
    CreateDir { path: PathBuf, source: io::Error },
    #[error("failed to open log file {path}: {source}")]
    OpenFile { path: PathBuf, source: io::Error },
}

/// Guard returned by [`init_file_logging`] that flushes the log file on drop.
#[derive(Debug)]
pub struct LogGuard {
    file: Arc<Mutex<File>>,
    path: PathBuf,
}

impl LogGuard {
    /// Returns the path to the active log file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Explicitly flushes buffered log output to the OS.
    pub fn flush(&self) -> io::Result<()> {
        let mut file = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        file.flush()
    }
}

impl Drop for LogGuard {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[derive(Clone)]
struct SharedFileWriter {
    file: Arc<Mutex<File>>,
}

struct LockedFileGuard<'a> {
    file: Arc<Mutex<File>>,
    _marker: std::marker::PhantomData<&'a ()>,
}

impl Write for LockedFileGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut file = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut file = self
            .file
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        file.flush()
    }
}

impl<'a> MakeWriter<'a> for SharedFileWriter {
    type Writer = LockedFileGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        LockedFileGuard {
            file: Arc::clone(&self.file),
            _marker: std::marker::PhantomData,
        }
    }
}

/// Initializes file logging at `$XDG_RUNTIME_DIR/rmux/<name>.log` (or `/tmp/rmux-<uid>/<name>.log`).
///
/// The returned [`LogGuard`] should be kept alive for the lifetime of the process so
/// buffered writes are flushed on exit.
pub fn init_file_logging(name: &str) -> Result<LogGuard, LoggingError> {
    let path = resolve_log_path(name);
    init_file_logging_at(&path)
}

/// Initializes file logging at an explicit `path`.
///
/// Creates parent directories if missing and opens the log file in append mode.
/// If a global `tracing` subscriber is already installed, returns `Ok(LogGuard)` without panicking.
pub fn init_file_logging_at(path: &Path) -> Result<LogGuard, LoggingError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|source| LoggingError::CreateDir {
                path: parent.to_path_buf(),
                source,
            })?;
        }
    }

    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|source| LoggingError::OpenFile {
            path: path.to_path_buf(),
            source,
        })?;

    let shared = Arc::new(Mutex::new(file));
    let writer = SharedFileWriter {
        file: Arc::clone(&shared),
    };

    let env_filter = EnvFilter::try_from_env("RMUX_LOG")
        .or_else(|_| EnvFilter::try_from_default_env())
        .unwrap_or_else(|_| EnvFilter::new("info"));

    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_ansi(false)
        .with_writer(writer)
        .try_init();

    Ok(LogGuard {
        file: shared,
        path: path.to_path_buf(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_file_logging_creates_parent_dir_and_file() {
        let dir = std::env::temp_dir().join(format!("rmux-log-test-{}", std::process::id()));
        let log_file = dir.join("nested").join("test.log");

        let guard = init_file_logging_at(&log_file).unwrap();
        assert_eq!(guard.path(), log_file.as_path());
        assert!(log_file.exists());
        guard.flush().unwrap();
        drop(guard);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

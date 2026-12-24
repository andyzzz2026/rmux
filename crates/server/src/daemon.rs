//! Unix domain socket security, lock-file coordination, and graceful shutdown signals.

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream as StdUnixStream;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use tokio::net::UnixListener;
use tokio::signal::unix::{signal, SignalKind};

/// Guard that holds the exclusive server lock file and removes `.sock`/`.lock` on drop.
pub struct SocketGuard {
    socket_path: PathBuf,
    lock_path: PathBuf,
    _lock_file: File,
}

impl SocketGuard {
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_file(&self.socket_path) {
            if err.kind() != ErrorKind::NotFound {
                tracing::debug!(
                    path = %self.socket_path.display(),
                    error = %err,
                    "failed to remove socket file on shutdown"
                );
            }
        }
        if let Err(err) = fs::remove_file(&self.lock_path) {
            if err.kind() != ErrorKind::NotFound {
                tracing::debug!(
                    path = %self.lock_path.display(),
                    error = %err,
                    "failed to remove lock file on shutdown"
                );
            }
        }
    }
}

/// Validates (or creates) the socket parent directory against symlink and permission attacks.
///
/// Guarantees the directory is not a symlink, is a real directory, is owned by `geteuid()`,
/// and has mode `0700`.
pub fn ensure_secure_socket_dir(dir: &Path) -> Result<()> {
    let euid = unsafe { libc::geteuid() };

    match fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                bail!(
                    "refusing to use symlink as socket directory: {}",
                    dir.display()
                );
            }
            if !meta.is_dir() {
                bail!("socket parent path is not a directory: {}", dir.display());
            }
            if meta.uid() != euid {
                bail!(
                    "socket directory {} is owned by uid {}, expected {}",
                    dir.display(),
                    meta.uid(),
                    euid
                );
            }
            fs::set_permissions(dir, Permissions::from_mode(0o700)).with_context(|| {
                format!("failed to chmod 0700 socket directory {}", dir.display())
            })?;
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(dir)
                .with_context(|| format!("failed to create socket directory {}", dir.display()))?;
            fs::set_permissions(dir, Permissions::from_mode(0o700)).with_context(|| {
                format!("failed to chmod 0700 socket directory {}", dir.display())
            })?;

            let meta = fs::symlink_metadata(dir).with_context(|| {
                format!("failed to stat created socket directory {}", dir.display())
            })?;
            if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != euid {
                bail!(
                    "created socket directory {} failed security verification",
                    dir.display()
                );
            }
        }
        Err(err) => {
            return Err(err)
                .with_context(|| format!("failed to inspect socket directory {}", dir.display()));
        }
    }

    Ok(())
}

/// Acquires an exclusive non-blocking `flock` on `lock_path`.
///
/// Returns `Ok(None)` if another server instance already holds the lock.
fn acquire_lock_file(lock_path: &Path) -> Result<Option<File>> {
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(lock_path)
        .with_context(|| format!("failed to open lock file {}", lock_path.display()))?;

    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        if err.kind() == ErrorKind::WouldBlock {
            return Ok(None);
        }
        return Err(err)
            .with_context(|| format!("failed to acquire flock on {}", lock_path.display()));
    }

    Ok(Some(file))
}

/// Secures the parent directory, coordinates with `<name>.lock`, removes stale sockets,
/// binds the `UnixListener`, and sets socket permissions to `0600`.
///
/// Returns `Ok(None)` if another live server is already bound to `socket_path`.
pub fn bind_socket(socket_path: &Path) -> Result<Option<(UnixListener, SocketGuard)>> {
    let parent = socket_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .with_context(|| {
            format!(
                "socket path has no parent directory: {}",
                socket_path.display()
            )
        })?;
    ensure_secure_socket_dir(parent)?;

    let lock_path = socket_path.with_extension("lock");
    let Some(lock_file) = acquire_lock_file(&lock_path)? else {
        tracing::info!(
            socket = %socket_path.display(),
            "another rmux server holds the lock file; exiting cleanly"
        );
        return Ok(None);
    };

    if let Ok(meta) = fs::symlink_metadata(socket_path) {
        if meta.file_type().is_symlink() {
            bail!(
                "refusing to bind over symlink at socket path: {}",
                socket_path.display()
            );
        }
        match StdUnixStream::connect(socket_path) {
            Ok(_) => {
                tracing::info!(
                    socket = %socket_path.display(),
                    "another rmux server is already listening; exiting cleanly"
                );
                return Ok(None);
            }
            Err(err)
                if err.kind() == ErrorKind::ConnectionRefused
                    || err.kind() == ErrorKind::NotFound =>
            {
                tracing::info!(
                    socket = %socket_path.display(),
                    "removing stale socket file"
                );
                match fs::remove_file(socket_path) {
                    Ok(()) => {}
                    Err(rm_err) if rm_err.kind() == ErrorKind::NotFound => {}
                    Err(rm_err) => {
                        return Err(rm_err).with_context(|| {
                            format!("failed to remove stale socket {}", socket_path.display())
                        });
                    }
                }
            }
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("failed to probe existing socket {}", socket_path.display())
                });
            }
        }
    }

    let listener = UnixListener::bind(socket_path)
        .with_context(|| format!("failed to bind Unix socket {}", socket_path.display()))?;
    fs::set_permissions(socket_path, Permissions::from_mode(0o600))
        .with_context(|| format!("failed to chmod 0600 socket file {}", socket_path.display()))?;

    let guard = SocketGuard {
        socket_path: socket_path.to_path_buf(),
        lock_path,
        _lock_file: lock_file,
    };
    Ok(Some((listener, guard)))
}

/// Resolves once either `SIGTERM` or `SIGINT` is received.
pub async fn wait_for_shutdown_signal() {
    let mut sigterm = signal(SignalKind::terminate()).ok();
    let ctrl_c = tokio::signal::ctrl_c();

    match sigterm.as_mut() {
        Some(term) => {
            tokio::select! {
                _ = term.recv() => {
                    tracing::info!("received SIGTERM");
                }
                _ = ctrl_c => {
                    tracing::info!("received SIGINT");
                }
            }
        }
        None => {
            let _ = ctrl_c.await;
            tracing::info!("received SIGINT");
        }
    }
}

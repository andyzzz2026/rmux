//! Runtime, socket, log, and configuration path resolution for `rmux`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use directories::BaseDirs;

/// Application directory name under XDG config/runtime directories.
pub const APP_DIR_NAME: &str = "rmux";

/// Default socket group name when none is specified.
pub const DEFAULT_SOCKET_GROUP: &str = "default";

/// Resolves the runtime directory for sockets and logs.
///
/// Priority:
/// 1. `$XDG_RUNTIME_DIR/rmux` (if `XDG_RUNTIME_DIR` is set and non-empty)
/// 2. `/tmp/rmux-<uid>`
pub fn resolve_runtime_dir() -> PathBuf {
    let xdg_runtime = std::env::var_os("XDG_RUNTIME_DIR");
    resolve_runtime_dir_from(xdg_runtime.as_deref(), current_uid())
}

/// Pure helper to resolve the runtime directory from an optional `XDG_RUNTIME_DIR` and UID.
pub fn resolve_runtime_dir_from(xdg_runtime_dir: Option<&OsStr>, uid: u32) -> PathBuf {
    if let Some(dir) = xdg_runtime_dir {
        if !dir.is_empty() {
            return PathBuf::from(dir).join(APP_DIR_NAME);
        }
    }
    PathBuf::from(format!("/tmp/{APP_DIR_NAME}-{uid}"))
}

/// Resolves the Unix domain socket path for an optional session group.
///
/// Returns `<runtime_dir>/default.sock` when `session_group` is `None` or empty,
/// otherwise `<runtime_dir>/<group>.sock`.
pub fn resolve_socket_path(session_group: Option<&str>) -> PathBuf {
    resolve_socket_path_in(&resolve_runtime_dir(), session_group)
}

/// Pure helper to resolve the socket path within an explicit `runtime_dir`.
pub fn resolve_socket_path_in(runtime_dir: &Path, session_group: Option<&str>) -> PathBuf {
    let group = session_group
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SOCKET_GROUP);
    runtime_dir.join(format!("{group}.sock"))
}

/// Resolves the log file path: `<runtime_dir>/<name>.log` (e.g. `server.log`, `client.log`).
pub fn resolve_log_path(name: &str) -> PathBuf {
    resolve_log_path_in(&resolve_runtime_dir(), name)
}

/// Pure helper to resolve the log file path within an explicit `runtime_dir`.
pub fn resolve_log_path_in(runtime_dir: &Path, name: &str) -> PathBuf {
    let clean_name = name.trim().trim_end_matches(".log");
    let file_stem = if clean_name.is_empty() {
        "rmux"
    } else {
        clean_name
    };
    runtime_dir.join(format!("{file_stem}.log"))
}

/// Resolves the user configuration file path (`~/.config/rmux/config.toml`).
pub fn resolve_config_path() -> PathBuf {
    if let Some(base_dirs) = BaseDirs::new() {
        return base_dirs
            .config_dir()
            .join(APP_DIR_NAME)
            .join("config.toml");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        return PathBuf::from(home)
            .join(".config")
            .join(APP_DIR_NAME)
            .join("config.toml");
    }
    PathBuf::from(format!(".config/{APP_DIR_NAME}/config.toml"))
}

/// Returns the current effective user ID without requiring `libc`.
fn current_uid() -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(meta) = std::fs::metadata("/proc/self") {
            return meta.uid();
        }
    }
    std::env::var("UID")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_dir_prefers_xdg_runtime_dir() {
        let dir = resolve_runtime_dir_from(Some(OsStr::new("/run/user/1000")), 1000);
        assert_eq!(dir, PathBuf::from("/run/user/1000/rmux"));
    }

    #[test]
    fn runtime_dir_falls_back_to_tmp_with_uid() {
        let dir_none = resolve_runtime_dir_from(None, 1001);
        assert_eq!(dir_none, PathBuf::from("/tmp/rmux-1001"));

        let dir_empty = resolve_runtime_dir_from(Some(OsStr::new("")), 1002);
        assert_eq!(dir_empty, PathBuf::from("/tmp/rmux-1002"));
    }

    #[test]
    fn socket_path_with_and_without_xdg_runtime_dir() {
        let with_xdg = resolve_runtime_dir_from(Some(OsStr::new("/run/user/1000")), 1000);
        assert_eq!(
            resolve_socket_path_in(&with_xdg, None),
            PathBuf::from("/run/user/1000/rmux/default.sock")
        );
        assert_eq!(
            resolve_socket_path_in(&with_xdg, Some("prod")),
            PathBuf::from("/run/user/1000/rmux/prod.sock")
        );

        let without_xdg = resolve_runtime_dir_from(None, 1000);
        assert_eq!(
            resolve_socket_path_in(&without_xdg, None),
            PathBuf::from("/tmp/rmux-1000/default.sock")
        );
        assert_eq!(
            resolve_socket_path_in(&without_xdg, Some("")),
            PathBuf::from("/tmp/rmux-1000/default.sock")
        );
    }

    #[test]
    fn log_path_resolves_server_and_client() {
        let runtime_dir = PathBuf::from("/run/user/1000/rmux");
        assert_eq!(
            resolve_log_path_in(&runtime_dir, "server"),
            PathBuf::from("/run/user/1000/rmux/server.log")
        );
        assert_eq!(
            resolve_log_path_in(&runtime_dir, "client.log"),
            PathBuf::from("/run/user/1000/rmux/client.log")
        );
    }
}

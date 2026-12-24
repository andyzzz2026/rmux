//! Layer 3 (Server Daemon & PTY Engine) for `rmux`.
//!
//! Exported as a library so Phase 8's single `rmux` CLI binary can invoke [`run_server`]
//! directly without refactoring.

pub mod client_conn;
pub mod daemon;
pub mod engine;
pub mod hub;

use std::path::PathBuf;

use anyhow::Result;
use rmux_common::{init_file_logging, resolve_socket_path, AppConfig};

use crate::daemon::bind_socket;
use crate::hub::ServerHub;

/// Starts the `rmux` background server daemon listening on a secure Unix domain socket.
///
/// If `socket_path` is `None`, resolves the default path via [`resolve_socket_path`].
/// If another live server already owns the socket, returns `Ok(())` cleanly.
pub async fn run_server(config: AppConfig, socket_path: Option<PathBuf>) -> Result<()> {
    let _log_guard = init_file_logging("server").ok();
    let config = config.sanitized();
    let sock_path = socket_path.unwrap_or_else(|| resolve_socket_path(None));

    tracing::info!(
        socket = %sock_path.display(),
        fps = config.fps,
        scrollback_lines = config.scrollback_lines,
        "starting rmux server daemon"
    );

    let Some((listener, _socket_guard)) = bind_socket(&sock_path)? else {
        return Ok(());
    };

    let mut hub = ServerHub::new(config);
    hub.run(listener).await;

    tracing::info!(socket = %sock_path.display(), "rmux server daemon stopped cleanly");
    Ok(())
}

//! Terminal safety guard, daemon auto-spawn, and cancel-safe Unix socket client connection.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use rmux_common::resolve_socket_path;
use rmux_protocol::codec::{read_msg, write_msg};
use rmux_protocol::{ClientMsg, ServerMsg, SessionSummary, PROTOCOL_VERSION};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// Bounded outbound client message queue capacity.
const OUTBOUND_QUEUE_CAP: usize = 128;

/// Bounded inbound server message queue capacity.
const INBOUND_QUEUE_CAP: usize = 256;

/// Backoff delays (ms) used when retrying connection after spawning a server daemon (~2.5s total).
const SPAWN_RETRY_BACKOFF_MS: &[u64] = &[
    10, 20, 40, 60, 100, 100, 100, 150, 150, 200, 200, 250, 250, 300, 300, 300,
];

/// Tracks whether the terminal is currently in raw/alternate-screen mode so the panic hook
/// only emits restore sequences when needed.
static TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);

/// Ensures the terminal is restored to its normal state on exit or panic.
///
/// Calls the exact reverse of setup:
/// `DisableBracketedPaste`, `DisableMouseCapture`, `LeaveAlternateScreen`, `disable_raw_mode()`.
pub struct TerminalGuard {
    restored: bool,
}

impl TerminalGuard {
    /// Enters raw mode, alternate screen, standard button-event mouse capture
    /// (without hover/motion mode `1003`), and bracketed paste, installing a panic hook.
    pub fn enter(mouse_enabled: bool) -> Result<Self> {
        install_panic_hook();

        enable_raw_mode().context("failed to enable terminal raw mode")?;
        TERMINAL_ACTIVE.store(true, Ordering::SeqCst);

        let mut stdout = io::stdout();
        let setup_res = if mouse_enabled {
            execute!(
                stdout,
                EnterAlternateScreen,
                EnableMouseCapture,
                EnableBracketedPaste
            )
        } else {
            execute!(stdout, EnterAlternateScreen, EnableBracketedPaste)
        };

        if let Err(err) = setup_res {
            restore_terminal_best_effort();
            return Err(err).context("failed to configure terminal modes");
        }

        Ok(Self { restored: false })
    }

    /// Explicitly restores the terminal immediately (idempotent).
    pub fn restore(&mut self) {
        if !self.restored {
            restore_terminal_best_effort();
            self.restored = true;
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

/// Restores terminal modes in exact reverse order, ignoring errors.
pub fn restore_terminal_best_effort() {
    let was_active = TERMINAL_ACTIVE.swap(false, Ordering::SeqCst);
    if !was_active {
        return;
    }
    let mut stdout = io::stdout();
    let _ = execute!(
        stdout,
        DisableBracketedPaste,
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    let _ = disable_raw_mode();
}

/// Installs a panic hook once that restores the terminal before delegating to the prior hook.
fn install_panic_hook() {
    use std::sync::Once;
    static HOOK_ONCE: Once = Once::new();
    HOOK_ONCE.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal_best_effort();
            prev(info);
        }));
    });
}

/// Cancel-safe Unix domain socket connection split into dedicated read and write tasks.
///
/// `codec::read_msg` never runs directly inside `tokio::select!`.
pub struct ClientConnection {
    outbound_tx: mpsc::Sender<ClientMsg>,
    inbound_rx: mpsc::Receiver<ServerMsg>,
    read_task: JoinHandle<()>,
    write_task: JoinHandle<()>,
}

impl ClientConnection {
    /// Wraps a connected [`UnixStream`] into split read/write tasks.
    pub fn from_stream(stream: UnixStream) -> Self {
        let (mut reader, mut writer) = stream.into_split();
        let (outbound_tx, mut outbound_rx) = mpsc::channel::<ClientMsg>(OUTBOUND_QUEUE_CAP);
        let (inbound_tx, inbound_rx) = mpsc::channel::<ServerMsg>(INBOUND_QUEUE_CAP);

        let read_task = tokio::spawn(async move {
            loop {
                match read_msg::<_, ServerMsg>(&mut reader).await {
                    Ok(Some(msg)) => {
                        if inbound_tx.send(msg).await.is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        tracing::debug!("server socket closed cleanly (EOF)");
                        break;
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "error reading ServerMsg from socket");
                        break;
                    }
                }
            }
        });

        let write_task = tokio::spawn(async move {
            while let Some(msg) = outbound_rx.recv().await {
                if let Err(err) = write_msg(&mut writer, &msg).await {
                    tracing::warn!(error = %err, "error writing ClientMsg to socket");
                    break;
                }
            }
        });

        Self {
            outbound_tx,
            inbound_rx,
            read_task,
            write_task,
        }
    }

    /// Sends a [`ClientMsg`] to the server via the dedicated writer task.
    pub async fn send(&self, msg: ClientMsg) -> Result<()> {
        self.outbound_tx
            .send(msg)
            .await
            .map_err(|_| anyhow::anyhow!("server connection write task closed"))
    }

    /// Receives the next [`ServerMsg`], or `None` if the connection closed.
    pub async fn recv(&mut self) -> Option<ServerMsg> {
        self.inbound_rx.recv().await
    }

    /// Returns a clone of the outbound sender channel.
    pub fn sender(&self) -> mpsc::Sender<ClientMsg> {
        self.outbound_tx.clone()
    }

    /// Shuts down the background tasks cleanly.
    pub fn abort(self) {
        self.read_task.abort();
        self.write_task.abort();
    }
}

/// Resolves the executable and arguments used to auto-spawn the background server daemon.
///
/// Prefers `std::env::current_exe()` with `"server"` (matching the Phase 8 unified `rmux` binary),
/// and falls back to a sibling `rmux-server` binary when running the standalone dev `rmux-client`.
pub fn resolve_server_command() -> Result<(PathBuf, Vec<&'static str>)> {
    let exe = std::env::current_exe().context("failed to determine current executable path")?;
    let file_name = exe.file_name().and_then(|n| n.to_str()).unwrap_or_default();

    if file_name.contains("rmux-client") {
        if let Some(parent) = exe.parent() {
            let sibling = parent.join("rmux-server");
            if sibling.exists() {
                return Ok((sibling, Vec::new()));
            }
        }
    }

    Ok((exe, vec!["server"]))
}

/// Spawns the background server daemon detached from the controlling terminal and stdio pipes.
///
/// Uses `setsid()` and `Stdio::null()` for stdin/stdout/stderr so SSH logout never hangs.
pub fn spawn_server_daemon(socket_path: &Path) -> Result<()> {
    let (program, args) = resolve_server_command()?;
    tracing::info!(
        program = %program.display(),
        ?args,
        socket = %socket_path.display(),
        "auto-spawning rmux server daemon"
    );

    let mut cmd = build_daemon_command(&program, &args, Some(socket_path));
    cmd.spawn()
        .with_context(|| format!("failed to spawn server daemon {}", program.display()))?;
    Ok(())
}

/// Constructs a properly detached [`Command`] with `Stdio::null()` and `setsid()`.
pub fn build_daemon_command(program: &Path, args: &[&str], socket_path: Option<&Path>) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Some(sock) = socket_path {
        cmd.env("RMUX_SOCKET_PATH", sock);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    let err = io::Error::last_os_error();
                    // Already a session leader or non-fatal EPERM; still continue.
                    if err.raw_os_error() != Some(libc::EPERM) {
                        return Err(err);
                    }
                }
                Ok(())
            });
        }
    }

    cmd
}

/// Connects to an already-running server daemon without spawning one.
pub async fn connect_existing(socket_path: &Path) -> Result<ClientConnection> {
    let stream = UnixStream::connect(socket_path)
        .await
        .with_context(|| format!("no rmux server running at {}", socket_path.display()))?;
    Ok(ClientConnection::from_stream(stream))
}

/// Connects to the server daemon, auto-spawning it and retrying with backoff if absent.
pub async fn connect_with_spawn(socket_path: &Path) -> Result<ClientConnection> {
    if let Ok(stream) = UnixStream::connect(socket_path).await {
        return Ok(ClientConnection::from_stream(stream));
    }

    spawn_server_daemon(socket_path)?;

    for delay_ms in SPAWN_RETRY_BACKOFF_MS {
        tokio::time::sleep(Duration::from_millis(*delay_ms)).await;
        if let Ok(stream) = UnixStream::connect(socket_path).await {
            return Ok(ClientConnection::from_stream(stream));
        }
    }

    bail!(
        "timed out waiting for rmux server to listen at {}",
        socket_path.display()
    );
}

/// Queries the running server for all sessions without auto-spawning a daemon.
pub async fn list_sessions(socket_path: Option<&Path>) -> Result<Vec<SessionSummary>> {
    let resolved;
    let path = match socket_path {
        Some(p) => p,
        None => {
            resolved = resolve_socket_path(None);
            resolved.as_path()
        }
    };

    let mut conn = connect_existing(path).await?;
    conn.send(ClientMsg::ListSessions).await?;

    let result = match tokio::time::timeout(Duration::from_secs(3), conn.recv()).await {
        Ok(Some(ServerMsg::SessionList { sessions })) => Ok(sessions),
        Ok(Some(ServerMsg::Error { message })) => bail!("server error: {message}"),
        Ok(Some(other)) => bail!("unexpected response to ListSessions: {other:?}"),
        Ok(None) => bail!("server closed connection before replying to ListSessions"),
        Err(_) => bail!("timed out waiting for ListSessions response"),
    };
    conn.abort();
    result
}

/// Kills a named session on the running server without auto-spawning a daemon.
pub async fn kill_session(socket_path: Option<&Path>, name: &str) -> Result<bool> {
    let resolved;
    let path = match socket_path {
        Some(p) => p,
        None => {
            resolved = resolve_socket_path(None);
            resolved.as_path()
        }
    };

    let mut conn = connect_existing(path).await?;
    conn.send(ClientMsg::KillSession {
        name: name.to_string(),
    })
    .await?;

    let result = match tokio::time::timeout(Duration::from_secs(3), conn.recv()).await {
        Ok(Some(ServerMsg::SessionKilled { existed, .. })) => Ok(existed),
        Ok(Some(ServerMsg::Error { message })) => bail!("server error: {message}"),
        Ok(Some(other)) => bail!("unexpected response to KillSession: {other:?}"),
        Ok(None) => bail!("server closed connection before replying to KillSession"),
        Err(_) => bail!("timed out waiting for KillSession response"),
    };
    conn.abort();
    result
}

/// Convenience helper for sending a `Hello` handshake message.
pub async fn send_hello(
    conn: &ClientConnection,
    session_name: Option<String>,
    create_if_missing: bool,
    cols: u16,
    rows: u16,
) -> Result<()> {
    conn.send(ClientMsg::Hello {
        protocol_version: PROTOCOL_VERSION,
        session_name,
        create_if_missing,
        cols,
        rows,
    })
    .await
}

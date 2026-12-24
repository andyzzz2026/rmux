//! Central cancel-safe server hub managing sessions, PTY panes, multi-client state,
//! and 30 FPS dirty-frame broadcasting.

use std::collections::HashMap;
use std::time::Duration;

use rmux_common::AppConfig;
use rmux_core::{
    workspace_area, ClosePaneOutcome, CloseWindowResult, PaneMetadata, SessionManager,
};
use rmux_protocol::{
    ClientId, ClientMsg, FocusDir, PaneId, ServerMsg, SessionId, SplitDir, ToastLevel,
    PROTOCOL_VERSION,
};
use tokio::net::UnixListener;
use tokio::sync::mpsc;
use tokio::time::{interval, MissedTickBehavior};

use crate::client_conn::{start_client_connection, ClientSender, HubEvent, SendStatus};
use crate::daemon::wait_for_shutdown_signal;
use crate::engine::{extract_pane_frame, PaneEvent, PtyPane, PtySpawnOptions};

/// Bounded capacity for incoming hub events from client I/O tasks.
const HUB_EVENT_CAP: usize = 512;
/// Bounded capacity for incoming PTY engine events.
const PANE_EVENT_CAP: usize = 1024;
/// Fallback terminal size if a client attaches with `0` width or height.
const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
/// Consecutive dropped frame ticks before disconnecting an unresponsive slow client.
const MAX_CONSECUTIVE_FRAME_DROPS: u32 = 300;
/// Short grace window after sending shutdown `Detached` notices so write tasks can flush.
const SHUTDOWN_FLUSH_DELAY: Duration = Duration::from_millis(50);

struct ClientState {
    tx: ClientSender,
    session_id: Option<SessionId>,
    cols: u16,
    rows: u16,
    needs_full_frame: bool,
    consecutive_drops: u32,
}

/// Owns all live server state and runs the single cancel-safe `tokio::select!` event loop.
pub struct ServerHub {
    config: AppConfig,
    sessions: SessionManager,
    panes: HashMap<PaneId, PtyPane>,
    clients: HashMap<ClientId, ClientState>,
    active_client_by_session: HashMap<SessionId, ClientId>,
    hub_tx: mpsc::Sender<HubEvent>,
    hub_rx: mpsc::Receiver<HubEvent>,
    pane_tx: mpsc::Sender<PaneEvent>,
    pane_rx: mpsc::Receiver<PaneEvent>,
    ever_had_session: bool,
}

impl ServerHub {
    /// Creates a new [`ServerHub`] configured by `config`.
    pub fn new(config: AppConfig) -> Self {
        let (hub_tx, hub_rx) = mpsc::channel(HUB_EVENT_CAP);
        let (pane_tx, pane_rx) = mpsc::channel(PANE_EVENT_CAP);
        Self {
            config,
            sessions: SessionManager::new(),
            panes: HashMap::new(),
            clients: HashMap::new(),
            active_client_by_session: HashMap::new(),
            hub_tx,
            hub_rx,
            pane_tx,
            pane_rx,
            ever_had_session: false,
        }
    }

    /// Runs the central daemon loop until a shutdown signal arrives or the server becomes idle
    /// after its last session closes with no remaining clients.
    pub async fn run(&mut self, listener: UnixListener) {
        let accept_hub_tx = self.hub_tx.clone();
        let accept_task = tokio::spawn(async move {
            let mut next_client_id: u32 = 1;
            loop {
                match listener.accept().await {
                    Ok((stream, _addr)) => {
                        let client_id = ClientId(next_client_id);
                        next_client_id = next_client_id.wrapping_add(1).max(1);
                        let tx = accept_hub_tx.clone();
                        tokio::spawn(async move {
                            start_client_connection(client_id, stream, tx).await;
                        });
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to accept client connection");
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                }
            }
        });

        let fps = u64::from(self.config.fps.max(1));
        let frame_ms = (1000 / fps).max(1);
        let mut render_ticker = interval(Duration::from_millis(frame_ms));
        render_ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        let shutdown_fut = wait_for_shutdown_signal();
        tokio::pin!(shutdown_fut);

        loop {
            tokio::select! {
                Some(event) = self.hub_rx.recv() => {
                    self.handle_hub_event(event).await;
                }
                Some(pane_event) = self.pane_rx.recv() => {
                    self.handle_pane_event(pane_event).await;
                }
                _ = render_ticker.tick() => {
                    self.flush_dirty_frames();
                }
                _ = &mut shutdown_fut => {
                    tracing::info!("server shutdown signal received");
                    break;
                }
            }

            if self.should_auto_shutdown() {
                tracing::info!("no sessions and no clients remaining; shutting down cleanly");
                break;
            }
        }

        accept_task.abort();
        self.shutdown_all().await;
    }

    fn should_auto_shutdown(&self) -> bool {
        self.ever_had_session
            && self.clients.is_empty()
            && self.sessions.list_sessions(|_| 0).is_empty()
    }

    async fn shutdown_all(&mut self) {
        let reason = Some("server shutting down".to_string());
        for client in self.clients.values() {
            client.tx.send_and_close(Some(ServerMsg::Detached {
                reason: reason.clone(),
            }));
        }
        self.clients.clear();

        tokio::time::sleep(SHUTDOWN_FLUSH_DELAY).await;

        let pane_ids: Vec<PaneId> = self.panes.keys().copied().collect();
        for pane_id in pane_ids {
            if let Some(mut pane) = self.panes.remove(&pane_id) {
                let _ = pane.shutdown().await;
            }
        }
    }

    async fn handle_hub_event(&mut self, event: HubEvent) {
        match event {
            HubEvent::ClientConnected { client_id, tx } => {
                tracing::debug!(client = client_id.0, "client connected");
                self.clients.insert(
                    client_id,
                    ClientState {
                        tx,
                        session_id: None,
                        cols: DEFAULT_COLS,
                        rows: DEFAULT_ROWS,
                        needs_full_frame: false,
                        consecutive_drops: 0,
                    },
                );
            }
            HubEvent::ClientMessage { client_id, msg } => {
                self.handle_client_msg(client_id, msg).await;
            }
            HubEvent::ClientDisconnected { client_id } => {
                tracing::debug!(client = client_id.0, "client disconnected");
                self.detach_client(client_id, false, None);
                self.clients.remove(&client_id);
            }
        }
    }

    async fn handle_client_msg(&mut self, client_id: ClientId, msg: ClientMsg) {
        if !self.clients.contains_key(&client_id) {
            return;
        }

        match msg {
            ClientMsg::Hello {
                protocol_version,
                session_name,
                create_if_missing,
                cols,
                rows,
            } => {
                self.handle_hello(
                    client_id,
                    protocol_version,
                    session_name,
                    create_if_missing,
                    cols,
                    rows,
                );
            }
            ClientMsg::ListSessions => {
                let sessions = self.list_sessions_summary();
                self.send_to_client(client_id, ServerMsg::SessionList { sessions });
            }
            ClientMsg::KillSession { name } => {
                self.handle_kill_session(client_id, name).await;
            }
            ClientMsg::Detach => {
                self.detach_client(client_id, true, Some("detached by user".to_string()));
                if let Some(client) = self.clients.get(&client_id) {
                    client.tx.close();
                }
            }
            ClientMsg::Input { pane_id, bytes } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_input(client_id, pane_id, bytes);
            }
            ClientMsg::Resize { cols, rows } => {
                self.handle_resize(client_id, cols, rows);
            }
            ClientMsg::Scroll {
                pane_id,
                delta,
                rel_col,
                rel_row,
            } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_scroll(client_id, pane_id, delta, rel_col, rel_row);
            }
            ClientMsg::ScrollToOffset { pane_id, offset } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    if self.session_contains_pane(session_id, pane_id) {
                        if let Some(pane) = self.panes.get_mut(&pane_id) {
                            pane.scroll_to_offset(offset);
                        }
                    }
                }
            }
            ClientMsg::SplitPane { pane_id, direction } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_split_pane(client_id, pane_id, direction);
            }
            ClientMsg::ClosePane { pane_id, force } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_close_pane(client_id, pane_id, force).await;
            }
            ClientMsg::FocusDirection { dir } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_focus_direction(client_id, dir);
            }
            ClientMsg::FocusPane { pane_id } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    if let Err(err) = self.sessions.focus_pane(session_id, pane_id) {
                        self.send_error(client_id, err.to_string());
                    } else {
                        self.broadcast_layout_and_frames(session_id);
                    }
                }
            }
            ClientMsg::SetSplitRatio { border_id, ratio } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    if let Err(err) = self.sessions.set_border_ratio(session_id, border_id, ratio) {
                        self.send_error(client_id, err.to_string());
                    } else {
                        self.recompute_session_layout(session_id, false);
                    }
                }
            }
            ClientMsg::ResizeActiveBorder { dir, delta_ratio } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    match self
                        .sessions
                        .resize_active_border(session_id, dir, delta_ratio)
                    {
                        Ok(Some(_)) => self.recompute_session_layout(session_id, false),
                        Ok(None) => {}
                        Err(err) => self.send_error(client_id, err.to_string()),
                    }
                }
            }
            ClientMsg::NewWindow { name } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_new_window(client_id, name);
            }
            ClientMsg::SwitchWindow { index } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    if let Err(err) = self.sessions.switch_window(session_id, index) {
                        self.send_error(client_id, err.to_string());
                    } else {
                        self.recompute_session_layout(session_id, true);
                    }
                }
            }
            ClientMsg::SwitchSession { name } => {
                self.handle_switch_session(client_id, name);
            }
            ClientMsg::RenameWindow { index, name } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    if let Err(err) = self.sessions.rename_window(session_id, index, name) {
                        self.send_error(client_id, err.to_string());
                    } else {
                        self.broadcast_layout(session_id);
                    }
                }
            }
            ClientMsg::CloseWindow { index } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                }
                self.handle_close_window(client_id, index).await;
            }
            ClientMsg::ToggleZoom { pane_id } => {
                if let Some(session_id) = self.client_session(client_id) {
                    self.mark_active_client(client_id, session_id);
                    match self.sessions.toggle_zoom(session_id, pane_id) {
                        Ok(_) => self.recompute_session_layout(session_id, true),
                        Err(err) => self.send_error(client_id, err.to_string()),
                    }
                }
            }
        }
    }

    fn handle_hello(
        &mut self,
        client_id: ClientId,
        protocol_version: u16,
        session_name: Option<String>,
        create_if_missing: bool,
        cols: u16,
        rows: u16,
    ) {
        if protocol_version != PROTOCOL_VERSION {
            let msg = format!(
                "Protocol version mismatch: client={protocol_version}, server={PROTOCOL_VERSION}"
            );
            if let Some(client) = self.clients.get(&client_id) {
                client
                    .tx
                    .send_and_close(Some(ServerMsg::Error { message: msg }));
            }
            return;
        }

        let name = normalize_session_name(session_name);
        let safe_cols = if cols == 0 { DEFAULT_COLS } else { cols };
        let safe_rows = if rows == 0 { DEFAULT_ROWS } else { rows };

        let existing = self.sessions.find_session_id_by_name(&name);
        let session_id = match existing {
            Some(id) => id,
            None if create_if_missing => {
                match self.create_session_with_pty(&name, safe_cols, safe_rows) {
                    Ok(id) => id,
                    Err(err) => {
                        if let Some(client) = self.clients.get(&client_id) {
                            client
                                .tx
                                .send_and_close(Some(ServerMsg::Error { message: err }));
                        }
                        return;
                    }
                }
            }
            None => {
                if let Some(client) = self.clients.get(&client_id) {
                    client.tx.send_and_close(Some(ServerMsg::Error {
                        message: "Session not found".to_string(),
                    }));
                }
                return;
            }
        };

        // If the client was previously attached to another session, detach it first.
        let old_session = self.clients.get(&client_id).and_then(|c| c.session_id);
        if let Some(prev_id) = old_session {
            if prev_id != session_id {
                if let Some(c) = self.clients.get_mut(&client_id) {
                    c.session_id = None;
                }
                self.clear_active_client_if(prev_id, client_id);
                self.recompute_session_layout(prev_id, false);
            }
        }

        if let Some(client) = self.clients.get_mut(&client_id) {
            client.session_id = Some(session_id);
            client.cols = safe_cols;
            client.rows = safe_rows;
            client.needs_full_frame = false;
            client.consecutive_drops = 0;
        }
        self.active_client_by_session.insert(session_id, client_id);

        self.send_to_client(
            client_id,
            ServerMsg::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                session_id,
                session_name: name,
                client_id,
            },
        );

        self.recompute_session_layout(session_id, false);
        self.send_all_active_frames_to_client(client_id, session_id);
    }

    fn handle_switch_session(&mut self, client_id: ClientId, name: String) {
        let trimmed = name.trim();
        let target_name = if trimmed.is_empty() {
            "default".to_string()
        } else {
            trimmed.to_string()
        };

        let (cols, rows, old_session) = match self.clients.get(&client_id) {
            Some(c) => (c.cols, c.rows, c.session_id),
            None => return,
        };

        let target_id = match self.sessions.find_session_id_by_name(&target_name) {
            Some(id) => id,
            None => match self.create_session_with_pty(&target_name, cols, rows) {
                Ok(id) => id,
                Err(err) => {
                    self.send_error(client_id, err);
                    return;
                }
            },
        };

        if let Some(client) = self.clients.get_mut(&client_id) {
            client.session_id = Some(target_id);
            client.needs_full_frame = false;
            client.consecutive_drops = 0;
        }

        if let Some(prev_id) = old_session {
            if prev_id != target_id {
                self.clear_active_client_if(prev_id, client_id);
                self.recompute_session_layout(prev_id, false);
            }
        }
        self.active_client_by_session.insert(target_id, client_id);

        self.send_to_client(
            client_id,
            ServerMsg::HelloAck {
                protocol_version: PROTOCOL_VERSION,
                session_id: target_id,
                session_name: target_name,
                client_id,
            },
        );
        self.recompute_session_layout(target_id, false);
        self.send_all_active_frames_to_client(client_id, target_id);
    }

    fn create_session_with_pty(
        &mut self,
        name: &str,
        cols: u16,
        rows: u16,
    ) -> Result<SessionId, String> {
        let (session_id, _window_id, pane_id) = self
            .sessions
            .create_session(name.to_string())
            .map_err(|e| e.to_string())?;

        let area = workspace_area(cols, rows);
        let inner = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.layout.compute_rects(area).0)
            .and_then(|rects| rects.into_iter().find(|(id, _, _)| *id == pane_id))
            .map(|(_, _, inner)| inner)
            .unwrap_or(area);

        if let Err(err) = self.spawn_pty_pane(pane_id, inner.width, inner.height) {
            self.sessions.remove_session(session_id);
            return Err(err);
        }

        self.ever_had_session = true;
        Ok(session_id)
    }

    fn spawn_pty_pane(&mut self, pane_id: PaneId, cols: u16, rows: u16) -> Result<(), String> {
        let opts = PtySpawnOptions::new(pane_id, cols.max(1), rows.max(1));
        let pane =
            PtyPane::spawn(opts, &self.config, self.pane_tx.clone()).map_err(|e| e.to_string())?;
        self.panes.insert(pane_id, pane);
        Ok(())
    }

    fn handle_input(&mut self, client_id: ClientId, pane_id: Option<PaneId>, bytes: Vec<u8>) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };
        let target = match pane_id {
            Some(id) if self.session_contains_pane(session_id, id) => id,
            Some(_) => return,
            None => match self.active_pane(session_id) {
                Some(id) => id,
                None => return,
            },
        };
        if let Some(pane) = self.panes.get_mut(&target) {
            if let Err(err) = pane.write_input(&bytes) {
                tracing::debug!(pane = target.0, error = %err, "failed to write PTY input");
            }
        }
    }

    fn handle_resize(&mut self, client_id: ClientId, cols: u16, rows: u16) {
        if cols == 0 || rows == 0 {
            return;
        }
        let Some(client) = self.clients.get_mut(&client_id) else {
            return;
        };
        client.cols = cols;
        client.rows = rows;
        let Some(session_id) = client.session_id else {
            return;
        };
        self.active_client_by_session.insert(session_id, client_id);
        self.recompute_session_layout(session_id, false);
    }

    fn handle_scroll(
        &mut self,
        client_id: ClientId,
        pane_id: Option<PaneId>,
        delta: i32,
        rel_col: Option<u16>,
        rel_row: Option<u16>,
    ) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };
        let target = match pane_id {
            Some(id) if self.session_contains_pane(session_id, id) => id,
            Some(_) => return,
            None => match self.active_pane(session_id) {
                Some(id) => id,
                None => return,
            },
        };
        if let Some(pane) = self.panes.get_mut(&target) {
            if let Err(err) = pane.scroll(delta, rel_col, rel_row) {
                tracing::debug!(pane = target.0, error = %err, "failed to scroll PTY pane");
            }
        }
    }

    fn handle_split_pane(&mut self, client_id: ClientId, target: Option<PaneId>, dir: SplitDir) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };

        let (new_pane_id, _) = match self.sessions.split_pane(session_id, target, dir) {
            Ok(res) => res,
            Err(err) => {
                self.send_error(client_id, err.to_string());
                return;
            }
        };

        let (cols, rows) = self.effective_session_size(session_id);
        let area = workspace_area(cols, rows);
        let inner = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.layout.compute_rects(area).0)
            .and_then(|rects| rects.into_iter().find(|(id, _, _)| *id == new_pane_id))
            .map(|(_, _, inner)| inner)
            .unwrap_or(area);

        if let Err(err) = self.spawn_pty_pane(new_pane_id, inner.width, inner.height) {
            let _ = self.sessions.close_pane(session_id, Some(new_pane_id));
            self.send_error(client_id, err);
            return;
        }

        self.recompute_session_layout(session_id, true);
    }

    async fn handle_close_pane(
        &mut self,
        client_id: ClientId,
        pane_id: Option<PaneId>,
        force: bool,
    ) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };
        let target = match pane_id {
            Some(id) => id,
            None => match self.active_pane(session_id) {
                Some(id) => id,
                None => return,
            },
        };

        if !self.session_contains_pane(session_id, target) {
            return;
        }

        if !force && self.config.confirm_close_busy_pane {
            let is_busy = self.panes.get(&target).is_some_and(PtyPane::is_busy);
            if is_busy {
                self.send_to_client(client_id, ServerMsg::ConfirmClosePane { pane_id: target });
                return;
            }
        }

        self.remove_and_shutdown_pane(session_id, target).await;
    }

    fn handle_focus_direction(&mut self, client_id: ClientId, dir: FocusDir) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };
        let (cols, rows) = self.effective_session_size(session_id);
        match self.sessions.focus_direction(session_id, cols, rows, dir) {
            Ok(Some(_)) => self.broadcast_layout(session_id),
            Ok(None) => {}
            Err(err) => self.send_error(client_id, err.to_string()),
        }
    }

    fn handle_new_window(&mut self, client_id: ClientId, name: Option<String>) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };
        let (_idx, _win_id, pane_id) = match self.sessions.new_window(session_id, name) {
            Ok(res) => res,
            Err(err) => {
                self.send_error(client_id, err.to_string());
                return;
            }
        };

        let (cols, rows) = self.effective_session_size(session_id);
        let area = workspace_area(cols, rows);
        let inner = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.layout.compute_rects(area).0)
            .and_then(|rects| rects.into_iter().find(|(id, _, _)| *id == pane_id))
            .map(|(_, _, inner)| inner)
            .unwrap_or(area);

        if let Err(err) = self.spawn_pty_pane(pane_id, inner.width, inner.height) {
            let _ = self.sessions.close_pane(session_id, Some(pane_id));
            self.send_error(client_id, err);
            return;
        }

        self.recompute_session_layout(session_id, true);
    }

    async fn handle_close_window(&mut self, client_id: ClientId, index: usize) {
        let Some(session_id) = self.client_session(client_id) else {
            return;
        };

        let pane_ids: Vec<PaneId> = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.windows.get(index))
            .map(|w| w.layout.panes())
            .unwrap_or_default();

        if pane_ids.is_empty()
            && self
                .sessions
                .get_session(session_id)
                .and_then(|s| s.windows.get(index))
                .is_none()
        {
            self.send_error(client_id, format!("window index out of bounds: {index}"));
            return;
        }

        for pane_id in pane_ids {
            if let Some(mut pane) = self.panes.remove(&pane_id) {
                let _ = pane.shutdown().await;
            }
        }

        match self.sessions.close_window(session_id, index) {
            Ok(CloseWindowResult::Closed { .. }) => {
                self.recompute_session_layout(session_id, true);
            }
            Ok(CloseWindowResult::SessionEmpty) => {
                self.detach_all_from_session(session_id, Some("session closed".to_string()));
            }
            Ok(CloseWindowResult::OutOfBounds) => {
                self.send_error(client_id, format!("window index out of bounds: {index}"));
            }
            Err(err) => {
                self.send_error(client_id, err.to_string());
            }
        }
    }

    async fn handle_kill_session(&mut self, caller_id: ClientId, name: String) {
        let Some(removed) = self.sessions.remove_session_by_name(&name) else {
            self.send_to_client(
                caller_id,
                ServerMsg::SessionKilled {
                    name,
                    existed: false,
                },
            );
            return;
        };

        self.detach_all_from_session(removed.id, Some("session killed".to_string()));

        let pane_ids: Vec<PaneId> = removed
            .windows
            .iter()
            .flat_map(|w| w.layout.panes())
            .collect();
        for pane_id in pane_ids {
            if let Some(mut pane) = self.panes.remove(&pane_id) {
                let _ = pane.shutdown().await;
            }
        }

        self.send_to_client(
            caller_id,
            ServerMsg::SessionKilled {
                name,
                existed: true,
            },
        );
    }

    async fn handle_pane_event(&mut self, event: PaneEvent) {
        match event {
            PaneEvent::Output(pane_id, bytes) => {
                if let Some(pane) = self.panes.get_mut(&pane_id) {
                    pane.feed_output(&bytes);
                }
            }
            PaneEvent::ClipboardCopy(pane_id, data_base64) => {
                if let Some(session_id) = self.find_session_for_pane(pane_id) {
                    self.broadcast_to_session(session_id, ServerMsg::ClipboardCopy { data_base64 });
                }
            }
            PaneEvent::Exited(pane_id, _code) => {
                if let Some(session_id) = self.find_session_for_pane(pane_id) {
                    self.remove_and_shutdown_pane(session_id, pane_id).await;
                } else if let Some(mut pane) = self.panes.remove(&pane_id) {
                    let _ = pane.shutdown().await;
                }
            }
        }
    }

    async fn remove_and_shutdown_pane(&mut self, session_id: SessionId, pane_id: PaneId) {
        if let Some(mut pane) = self.panes.remove(&pane_id) {
            let _ = pane.shutdown().await;
        }

        match self.sessions.close_pane(session_id, Some(pane_id)) {
            Ok(ClosePaneOutcome::Focused { .. }) | Ok(ClosePaneOutcome::WindowClosed { .. }) => {
                self.recompute_session_layout(session_id, true);
            }
            Ok(ClosePaneOutcome::SessionClosed { session_id }) => {
                self.detach_all_from_session(session_id, Some("session closed".to_string()));
            }
            Ok(ClosePaneOutcome::NotFound) => {}
            Err(err) => {
                tracing::debug!(error = %err, "error closing pane in session manager");
            }
        }
    }

    /// Recomputes effective session size (preferring the active client), resizes panes if changed,
    /// and broadcasts `LayoutUpdate` (and optionally all active `PaneFrame`s).
    fn recompute_session_layout(&mut self, session_id: SessionId, send_all_frames: bool) {
        let Some(session) = self.sessions.get_session(session_id) else {
            return;
        };
        let (cols, rows) = self.effective_session_size(session_id);
        let area = workspace_area(cols, rows);
        let active_window_idx = session.active_window_idx;

        // Resize all panes across all windows so switching windows never shows stale dimensions.
        // For the active window, respect `zoomed_pane` so the maximized PTY matches full workspace size.
        let mut resize_targets = Vec::new();
        for (idx, window) in session.windows.iter().enumerate() {
            let (rects, _) = if idx == active_window_idx {
                window.compute_rects(area)
            } else {
                window.layout.compute_rects(area)
            };
            for (pane_id, _outer, inner) in rects {
                resize_targets.push((pane_id, inner.width, inner.height));
            }
        }

        for (pane_id, width, height) in resize_targets {
            if let Some(pane) = self.panes.get_mut(&pane_id) {
                if pane.size() != (width.max(1), height.max(1)) {
                    if let Err(err) = pane.resize(width, height) {
                        tracing::debug!(pane = pane_id.0, error = %err, "failed to resize PTY");
                    }
                }
            }
        }

        if send_all_frames {
            self.broadcast_layout_and_frames(session_id);
        } else {
            self.broadcast_layout(session_id);
        }
    }

    fn flush_dirty_frames(&mut self) {
        let session_ids: Vec<SessionId> =
            self.clients.values().filter_map(|c| c.session_id).collect();

        // Deduplicate attached session IDs.
        let mut seen = Vec::new();
        for sid in session_ids {
            if !seen.contains(&sid) {
                seen.push(sid);
            }
        }

        let mut slow_clients_to_drop = Vec::new();

        for session_id in seen {
            // Check if any attached client needs a full resync after recovering from backpressure.
            let resync_clients: Vec<ClientId> = self
                .clients
                .iter()
                .filter(|(_, c)| c.session_id == Some(session_id) && c.needs_full_frame)
                .map(|(id, _)| *id)
                .collect();

            for cid in resync_clients {
                if let Some(layout) = self.build_layout_for_session(session_id) {
                    if let Some(client) = self.clients.get_mut(&cid) {
                        match client.tx.try_send(layout) {
                            SendStatus::Sent => {
                                client.needs_full_frame = false;
                                client.consecutive_drops = 0;
                            }
                            SendStatus::Full => {
                                client.consecutive_drops += 1;
                                if client.consecutive_drops >= MAX_CONSECUTIVE_FRAME_DROPS {
                                    slow_clients_to_drop.push(cid);
                                }
                                continue;
                            }
                            SendStatus::Closed => {
                                slow_clients_to_drop.push(cid);
                                continue;
                            }
                        }
                    }
                }
                self.send_all_active_frames_to_client(cid, session_id);
            }

            let pane_ids: Vec<PaneId> = self
                .sessions
                .get_session(session_id)
                .and_then(|s| s.active_window())
                .map(|w| w.layout.panes())
                .unwrap_or_default();

            let attached_clients: Vec<ClientId> = self
                .clients
                .iter()
                .filter(|(_, c)| c.session_id == Some(session_id) && !c.needs_full_frame)
                .map(|(id, _)| *id)
                .collect();

            if attached_clients.is_empty() {
                continue;
            }

            for pane_id in pane_ids {
                let frame = {
                    let Some(pane) = self.panes.get_mut(&pane_id) else {
                        continue;
                    };
                    if !pane.is_dirty() {
                        continue;
                    }
                    let frame = extract_pane_frame(pane);
                    pane.clear_dirty();
                    frame
                };

                for &cid in &attached_clients {
                    if let Some(client) = self.clients.get_mut(&cid) {
                        match client.tx.try_send(frame.clone()) {
                            SendStatus::Sent => {
                                client.consecutive_drops = 0;
                            }
                            SendStatus::Full => {
                                client.needs_full_frame = true;
                                client.consecutive_drops += 1;
                                if client.consecutive_drops >= MAX_CONSECUTIVE_FRAME_DROPS {
                                    slow_clients_to_drop.push(cid);
                                }
                            }
                            SendStatus::Closed => {
                                slow_clients_to_drop.push(cid);
                            }
                        }
                    }
                }
            }
        }

        for cid in slow_clients_to_drop {
            if let Some(client) = self.clients.get(&cid) {
                client.tx.send_and_close(Some(ServerMsg::Toast {
                    level: ToastLevel::Warning,
                    message: "disconnected: client too slow".to_string(),
                }));
            }
            self.detach_client(cid, false, None);
            self.clients.remove(&cid);
        }
    }

    fn detach_client(&mut self, client_id: ClientId, send_msg: bool, reason: Option<String>) {
        let session_id = {
            let Some(client) = self.clients.get_mut(&client_id) else {
                return;
            };
            let sid = client.session_id.take();
            if send_msg {
                let _ = client.tx.try_send(ServerMsg::Detached { reason });
            }
            sid
        };

        if let Some(session_id) = session_id {
            self.clear_active_client_if(session_id, client_id);
            // Recompute effective session size for any remaining attached clients.
            if self.attached_client_count(session_id) > 0 {
                self.recompute_session_layout(session_id, false);
            } else {
                self.active_client_by_session.remove(&session_id);
            }
        }
    }

    fn detach_all_from_session(&mut self, session_id: SessionId, reason: Option<String>) {
        self.active_client_by_session.remove(&session_id);
        let clients: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, c)| c.session_id == Some(session_id))
            .map(|(id, _)| *id)
            .collect();

        for cid in clients {
            if let Some(client) = self.clients.get_mut(&cid) {
                client.session_id = None;
                let _ = client.tx.try_send(ServerMsg::Detached {
                    reason: reason.clone(),
                });
            }
        }
    }

    fn mark_active_client(&mut self, client_id: ClientId, session_id: SessionId) {
        let prev = self.active_client_by_session.get(&session_id).copied();
        if prev == Some(client_id) {
            return;
        }
        let prev_size = prev
            .and_then(|pid| self.clients.get(&pid))
            .filter(|c| c.session_id == Some(session_id) && c.cols > 0 && c.rows > 0)
            .map(|c| (c.cols, c.rows));
        let new_size = self
            .clients
            .get(&client_id)
            .filter(|c| c.session_id == Some(session_id) && c.cols > 0 && c.rows > 0)
            .map(|c| (c.cols, c.rows));

        self.active_client_by_session.insert(session_id, client_id);
        if prev_size != new_size {
            self.recompute_session_layout(session_id, false);
        }
    }

    fn clear_active_client_if(&mut self, session_id: SessionId, client_id: ClientId) {
        if self.active_client_by_session.get(&session_id) == Some(&client_id) {
            let fallback = self
                .clients
                .iter()
                .filter(|(id, c)| {
                    **id != client_id
                        && c.session_id == Some(session_id)
                        && c.cols > 0
                        && c.rows > 0
                })
                .map(|(id, _)| *id)
                .next();
            if let Some(next_id) = fallback {
                self.active_client_by_session.insert(session_id, next_id);
            } else {
                self.active_client_by_session.remove(&session_id);
            }
        }
    }

    fn effective_session_size(&self, session_id: SessionId) -> (u16, u16) {
        if let Some(&active_id) = self.active_client_by_session.get(&session_id) {
            if let Some(client) = self.clients.get(&active_id) {
                if client.session_id == Some(session_id) && client.cols > 0 && client.rows > 0 {
                    return (client.cols, client.rows);
                }
            }
        }

        // Fallback if no active client is recorded (pick any attached client with valid size).
        for client in self.clients.values() {
            if client.session_id == Some(session_id) && client.cols > 0 && client.rows > 0 {
                return (client.cols, client.rows);
            }
        }

        (DEFAULT_COLS, DEFAULT_ROWS)
    }

    fn build_layout_for_session(&self, session_id: SessionId) -> Option<ServerMsg> {
        let (cols, rows) = self.effective_session_size(session_id);
        self.sessions
            .build_layout_update(session_id, cols, rows, |pane_id| {
                if let Some(pane) = self.panes.get(&pane_id) {
                    PaneMetadata {
                        title: pane.title().to_string(),
                        scroll_offset: pane.scroll_offset(),
                        scrollback_len: pane.scrollback_len(),
                        modes: pane.mode_flags(),
                        is_busy: pane.is_busy(),
                    }
                } else {
                    PaneMetadata::default()
                }
            })
            .ok()
    }

    fn broadcast_layout(&mut self, session_id: SessionId) {
        if let Some(layout) = self.build_layout_for_session(session_id) {
            self.broadcast_to_session(session_id, layout);
        }
    }

    fn broadcast_layout_and_frames(&mut self, session_id: SessionId) {
        self.broadcast_layout(session_id);
        let attached: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, c)| c.session_id == Some(session_id))
            .map(|(id, _)| *id)
            .collect();

        let pane_ids: Vec<PaneId> = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.layout.panes())
            .unwrap_or_default();

        for pane_id in pane_ids {
            let Some(pane) = self.panes.get_mut(&pane_id) else {
                continue;
            };
            let frame = extract_pane_frame(pane);
            pane.clear_dirty();
            for &cid in &attached {
                self.send_to_client(cid, frame.clone());
            }
        }
    }

    fn send_all_active_frames_to_client(&mut self, client_id: ClientId, session_id: SessionId) {
        let pane_ids: Vec<PaneId> = self
            .sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.layout.panes())
            .unwrap_or_default();

        for pane_id in pane_ids {
            let Some(pane) = self.panes.get_mut(&pane_id) else {
                continue;
            };
            let frame = extract_pane_frame(pane);
            self.send_to_client(client_id, frame);
        }
    }

    fn broadcast_to_session(&mut self, session_id: SessionId, msg: ServerMsg) {
        let clients: Vec<ClientId> = self
            .clients
            .iter()
            .filter(|(_, c)| c.session_id == Some(session_id))
            .map(|(id, _)| *id)
            .collect();

        for cid in clients {
            if let Some(client) = self.clients.get_mut(&cid) {
                if client.tx.try_send(msg.clone()) == SendStatus::Full {
                    client.needs_full_frame = true;
                }
            }
        }
    }

    fn send_to_client(&self, client_id: ClientId, msg: ServerMsg) {
        if let Some(client) = self.clients.get(&client_id) {
            let _ = client.tx.try_send(msg);
        }
    }

    fn send_error(&self, client_id: ClientId, message: String) {
        self.send_to_client(client_id, ServerMsg::Error { message });
    }

    fn client_session(&self, client_id: ClientId) -> Option<SessionId> {
        self.clients.get(&client_id).and_then(|c| c.session_id)
    }

    fn active_pane(&self, session_id: SessionId) -> Option<PaneId> {
        self.sessions
            .get_session(session_id)
            .and_then(|s| s.active_window())
            .map(|w| w.active_pane)
    }

    fn session_contains_pane(&self, session_id: SessionId, pane_id: PaneId) -> bool {
        self.sessions
            .get_session(session_id)
            .and_then(|s| s.find_pane_window_idx(pane_id))
            .is_some()
    }

    fn find_session_for_pane(&self, pane_id: PaneId) -> Option<SessionId> {
        self.sessions
            .list_sessions(|_| 0)
            .into_iter()
            .find_map(|summary| {
                if self.session_contains_pane(summary.id, pane_id) {
                    Some(summary.id)
                } else {
                    None
                }
            })
    }

    fn attached_client_count(&self, session_id: SessionId) -> usize {
        self.clients
            .values()
            .filter(|c| c.session_id == Some(session_id))
            .count()
    }

    fn list_sessions_summary(&self) -> Vec<rmux_protocol::SessionSummary> {
        self.sessions
            .list_sessions(|sid| self.attached_client_count(sid))
    }
}

fn normalize_session_name(name: Option<String>) -> String {
    match name {
        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
        _ => "default".to_string(),
    }
}

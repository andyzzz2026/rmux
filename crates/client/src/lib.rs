//! Layer 4 (Client UI & Interaction) for `rmux`.
//!
//! Exported as a library so Phase 8's single `rmux` CLI binary can invoke [`run_client`],
//! [`list_sessions`], and [`kill_session`] directly without refactoring.

pub mod app_state;
pub mod connection;
pub mod input;
pub mod theme;
pub mod ui;

use std::io;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
};
use crossterm::execute;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use rmux_common::{init_file_logging, resolve_socket_path, AppConfig};
use rmux_protocol::{ClientMsg, ServerMsg, SplitDir, ToastLevel};
use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;

pub use crate::app_state::ClientOptions;
pub use crate::connection::{kill_session, list_sessions};

use crate::app_state::{ClientViewState, OverlayState};
use crate::connection::{
    connect_existing, connect_with_spawn, send_hello, ClientConnection, TerminalGuard,
};
use crate::input::{
    encode_key_event, encode_paste, write_osc52, KeyAction, KeyMatch, Keymap, MouseController,
    MouseOutcome,
};
use crate::theme::Theme;
use crate::ui::layout_cache::{LayoutCache, UiAction};
use crate::ui::render_app;

/// Number of scrollback lines moved per `Shift+PageUp/PageDown` or `Alt+PageUp/PageDown`.
const KEYBOARD_SCROLL_LINES: i32 = 10;

/// Starts the `rmux` TUI client and attaches to a server session.
///
/// Only auto-spawns the server daemon when `options.create_if_missing` is `true`.
/// Restores terminal modes cleanly on exit, detach, error, or panic.
pub async fn run_client(config: AppConfig, options: ClientOptions) -> Result<()> {
    let _log_guard = init_file_logging("client").ok();
    let config = config.sanitized();
    let sock_path = options
        .socket_path
        .clone()
        .unwrap_or_else(|| resolve_socket_path(None));

    tracing::info!(
        socket = %sock_path.display(),
        session = ?options.session_name,
        create_if_missing = options.create_if_missing,
        fps = config.fps,
        "starting rmux client"
    );

    let mut conn = if options.create_if_missing {
        connect_with_spawn(&sock_path).await?
    } else {
        connect_existing(&sock_path).await?
    };

    let (cols, rows) = query_terminal_size();
    let mut last_sent_size = (cols, rows);
    send_hello(
        &conn,
        options.session_name.clone(),
        options.create_if_missing,
        cols,
        rows,
    )
    .await?;

    let mut term_guard = TerminalGuard::enter(config.mouse_enabled)?;
    let backend = CrosstermBackend::new(io::stdout());
    let mut terminal = Terminal::new(backend)?;

    if let Ok(rect) = terminal.size() {
        if rect.width > 0 && rect.height > 0 && (rect.width, rect.height) != last_sent_size {
            last_sent_size = (rect.width, rect.height);
            let _ = conn
                .send(ClientMsg::Resize {
                    cols: rect.width,
                    rows: rect.height,
                })
                .await;
        }
    }

    let theme = Theme::resolve(config.theme, config.icons);
    let initial_session = options
        .session_name
        .unwrap_or_else(|| "default".to_string());
    let mut state = ClientViewState::new(initial_session, config.mouse_enabled);
    let mut cache = LayoutCache::new();
    let mut keymap = Keymap::from_config(&config.keybindings);
    let mut mouse = MouseController::new();

    // Read terminal events on a dedicated blocking task so tokio::select! stays responsive.
    let (ev_tx, mut ev_rx) = mpsc::channel::<Event>(128);
    let ev_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ev_stop_worker = std::sync::Arc::clone(&ev_stop);
    let ev_task = tokio::task::spawn_blocking(move || {
        while !ev_stop_worker.load(std::sync::atomic::Ordering::Relaxed) {
            match event::poll(Duration::from_millis(50)) {
                Ok(true) => match event::read() {
                    Ok(ev) => {
                        if ev_tx.blocking_send(ev).is_err() {
                            break;
                        }
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "failed to read crossterm event");
                        break;
                    }
                },
                Ok(false) => {}
                Err(err) => {
                    tracing::warn!(error = %err, "failed to poll crossterm events");
                    break;
                }
            }
        }
    });

    let frame_interval = Duration::from_millis((1000 / u64::from(config.fps.max(1))).max(16));
    let mut render_ticker = tokio::time::interval(frame_interval);
    render_ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut dirty = true;
    let mut unexpected_eof = false;
    let mut detach_reason: Option<String> = None;

    loop {
        tokio::select! {
            server_msg = conn.recv() => {
                match server_msg {
                    Some(ServerMsg::Detached { reason }) => {
                        detach_reason = reason;
                        break;
                    }
                    Some(ServerMsg::ClipboardCopy { data_base64 }) => {
                        if let Err(err) = write_osc52(&mut io::stdout(), &data_base64) {
                            tracing::warn!(error = %err, "failed to write OSC 52 sequence");
                        }
                    }
                    Some(msg) => {
                        state.apply_server_msg(msg, Instant::now());
                        dirty = true;
                    }
                    None => {
                        unexpected_eof = true;
                        break;
                    }
                }
            }
            ev = ev_rx.recv() => {
                let Some(ev) = ev else { break; };
                let now = Instant::now();
                match ev {
                    Event::Resize(new_cols, new_rows) => {
                        if new_cols > 0 && new_rows > 0 {
                            last_sent_size = (new_cols, new_rows);
                            let _ = conn.send(ClientMsg::Resize { cols: new_cols, rows: new_rows }).await;
                            dirty = true;
                        }
                    }
                    Event::Key(key) => {
                        if handle_overlay_key(key, &mut state, &conn).await {
                            dirty = true;
                            continue;
                        }
                        let prev_cmd_mode = state.command_mode;
                        let matched = keymap.match_key(key);
                        state.command_mode = keymap.is_prefix_pending();
                        if state.command_mode != prev_cmd_mode {
                            dirty = true;
                        }
                        match matched {
                            KeyMatch::Action(action) => {
                                handle_key_action(action, &mut state, &conn, now).await;
                                dirty = true;
                            }
                            KeyMatch::ConsumedPrefix | KeyMatch::Ignored => {}
                            KeyMatch::ForwardLiteral(lit) => {
                                let modes = state.focused_pane_modes();
                                if let Some(bytes) = encode_key_event(lit, modes) {
                                    let _ = conn
                                        .send(ClientMsg::Input {
                                            pane_id: state.focused_pane_id(),
                                            bytes,
                                        })
                                        .await;
                                }
                            }
                            KeyMatch::Unmatched => {
                                let modes = state.focused_pane_modes();
                                if let Some(bytes) = encode_key_event(key, modes) {
                                    let _ = conn
                                        .send(ClientMsg::Input {
                                            pane_id: state.focused_pane_id(),
                                            bytes,
                                        })
                                        .await;
                                }
                            }
                        }
                    }
                    Event::Paste(text) => {
                        if let OverlayState::RenameWindow { input, .. } = &mut state.overlay {
                            input.push_str(&text.replace(['\r', '\n'], ""));
                            dirty = true;
                        } else if state.overlay == OverlayState::None {
                            let modes = state.focused_pane_modes();
                            let bytes = encode_paste(&text, modes);
                            let _ = conn
                                .send(ClientMsg::Input {
                                    pane_id: state.focused_pane_id(),
                                    bytes,
                                })
                                .await;
                        }
                    }
                    Event::Mouse(mouse_ev) => {
                        if state.overlay != OverlayState::None {
                            continue;
                        }
                        match mouse.handle_mouse(mouse_ev, &state, &cache, now) {
                            MouseOutcome::Send(msgs) => {
                                for msg in msgs {
                                    let _ = conn.send(msg).await;
                                }
                                dirty = true;
                            }
                            MouseOutcome::OpenSessionPicker => {
                                open_session_picker(&mut state, &conn).await;
                                dirty = true;
                            }
                            MouseOutcome::OpenRenameWindow { index } => {
                                open_rename_window(&mut state, Some(index));
                                dirty = true;
                            }
                            MouseOutcome::UiAction(action) => {
                                handle_ui_action(action, &mut state, &conn, now).await;
                                dirty = true;
                            }
                            MouseOutcome::None => {}
                        }
                    }
                    _ => {}
                }
            }
            _ = render_ticker.tick() => {
                if let Ok(rect) = terminal.size() {
                    if rect.width > 0 && rect.height > 0 && (rect.width, rect.height) != last_sent_size {
                        last_sent_size = (rect.width, rect.height);
                        let _ = conn
                            .send(ClientMsg::Resize {
                                cols: rect.width,
                                rows: rect.height,
                            })
                            .await;
                        dirty = true;
                    }
                }
                let now = Instant::now();
                let had_toast = state.toast.is_some();
                state.expire_toast(now);
                if had_toast && state.toast.is_none() {
                    dirty = true;
                }
                if dirty {
                    state.refresh_clock();
                    terminal.draw(|frame| {
                        render_app(frame, &state, &theme, &mut cache);
                    })?;
                    dirty = false;
                }
            }
        }
    }

    ev_stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = ev_task.await;
    conn.abort();

    // Always restore terminal BEFORE printing any error message to stderr.
    drop(terminal);
    term_guard.restore();

    if unexpected_eof {
        bail!("lost connection to rmux server at {}", sock_path.display());
    }
    if let Some(reason) = detach_reason {
        tracing::info!(%reason, "detached from rmux server");
    }

    Ok(())
}

async fn handle_overlay_key(
    key: KeyEvent,
    state: &mut ClientViewState,
    conn: &ClientConnection,
) -> bool {
    if state.overlay == OverlayState::None {
        return false;
    }
    if key.kind == KeyEventKind::Release {
        return true;
    }

    match &mut state.overlay {
        OverlayState::None => return false,
        OverlayState::SessionPicker { sessions, selected } => match key.code {
            KeyCode::Esc => {
                state.overlay = OverlayState::None;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                *selected = selected.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if !sessions.is_empty() {
                    *selected = (*selected + 1).min(sessions.len() - 1);
                }
            }
            KeyCode::Enter => {
                let target = sessions.get(*selected).map(|s| s.name.clone());
                state.overlay = OverlayState::None;
                if let Some(name) = target {
                    let _ = conn.send(ClientMsg::SwitchSession { name }).await;
                }
            }
            _ => {}
        },
        OverlayState::RenameWindow { index, input } => match key.code {
            KeyCode::Esc => {
                state.overlay = OverlayState::None;
            }
            KeyCode::Backspace => {
                input.pop();
            }
            KeyCode::Enter => {
                let idx = *index;
                let name = input.trim().to_string();
                state.overlay = OverlayState::None;
                if !name.is_empty() {
                    let _ = conn
                        .send(ClientMsg::RenameWindow { index: idx, name })
                        .await;
                }
            }
            KeyCode::Char(c)
                if !key.modifiers.intersects(
                    crossterm::event::KeyModifiers::CONTROL | crossterm::event::KeyModifiers::ALT,
                ) =>
            {
                input.push(c);
            }
            _ => {}
        },
        OverlayState::ConfirmClosePane { pane_id } => match key.code {
            KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                let id = *pane_id;
                state.overlay = OverlayState::None;
                let _ = conn
                    .send(ClientMsg::ClosePane {
                        pane_id: Some(id),
                        force: true,
                    })
                    .await;
            }
            KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                state.overlay = OverlayState::None;
            }
            _ => {}
        },
    }

    true
}

async fn handle_key_action(
    action: KeyAction,
    state: &mut ClientViewState,
    conn: &ClientConnection,
    now: Instant,
) {
    match action {
        KeyAction::NewWindow => {
            let _ = conn.send(ClientMsg::NewWindow { name: None }).await;
        }
        KeyAction::SplitVertical => {
            let _ = conn
                .send(ClientMsg::SplitPane {
                    pane_id: None,
                    direction: SplitDir::Vertical,
                })
                .await;
        }
        KeyAction::SplitHorizontal => {
            let _ = conn
                .send(ClientMsg::SplitPane {
                    pane_id: None,
                    direction: SplitDir::Horizontal,
                })
                .await;
        }
        KeyAction::ClosePane => {
            let _ = conn
                .send(ClientMsg::ClosePane {
                    pane_id: None,
                    force: false,
                })
                .await;
        }
        KeyAction::Detach => {
            let _ = conn.send(ClientMsg::Detach).await;
        }
        KeyAction::RenameWindow => {
            open_rename_window(state, None);
        }
        KeyAction::SessionPicker => {
            open_session_picker(state, conn).await;
        }
        KeyAction::ToggleMouse => {
            toggle_mouse_capture(state, now);
        }
        KeyAction::ToggleZoom => {
            let _ = conn.send(ClientMsg::ToggleZoom { pane_id: None }).await;
        }
        KeyAction::Focus(dir) => {
            let _ = conn.send(ClientMsg::FocusDirection { dir }).await;
        }
        KeyAction::ResizeBorder { dir, delta_ratio } => {
            let _ = conn
                .send(ClientMsg::ResizeActiveBorder { dir, delta_ratio })
                .await;
        }
        KeyAction::ScrollUp => {
            let _ = conn
                .send(ClientMsg::Scroll {
                    pane_id: None,
                    delta: -KEYBOARD_SCROLL_LINES,
                    rel_col: None,
                    rel_row: None,
                })
                .await;
        }
        KeyAction::ScrollDown => {
            let _ = conn
                .send(ClientMsg::Scroll {
                    pane_id: None,
                    delta: KEYBOARD_SCROLL_LINES,
                    rel_col: None,
                    rel_row: None,
                })
                .await;
        }
        KeyAction::SwitchWindow(index) => {
            let _ = conn.send(ClientMsg::SwitchWindow { index }).await;
        }
    }
}

async fn handle_ui_action(
    action: UiAction,
    state: &mut ClientViewState,
    conn: &ClientConnection,
    now: Instant,
) {
    match action {
        UiAction::NewTab => handle_key_action(KeyAction::NewWindow, state, conn, now).await,
        UiAction::SplitVertical => {
            handle_key_action(KeyAction::SplitVertical, state, conn, now).await
        }
        UiAction::SplitHorizontal => {
            handle_key_action(KeyAction::SplitHorizontal, state, conn, now).await
        }
        UiAction::ClosePane => handle_key_action(KeyAction::ClosePane, state, conn, now).await,
        UiAction::Detach => handle_key_action(KeyAction::Detach, state, conn, now).await,
        UiAction::ToggleMouse => toggle_mouse_capture(state, now),
    }
}

async fn open_session_picker(state: &mut ClientViewState, conn: &ClientConnection) {
    state.overlay = OverlayState::SessionPicker {
        sessions: Vec::new(),
        selected: 0,
    };
    let _ = conn.send(ClientMsg::ListSessions).await;
}

fn open_rename_window(state: &mut ClientViewState, target_index: Option<usize>) {
    let tab = if let Some(idx) = target_index {
        state
            .tabs
            .iter()
            .find(|t| t.index == idx)
            .map(|t| (t.index, t.name.clone()))
    } else {
        state
            .active_tab()
            .map(|(idx, name)| (idx, name.to_string()))
    };

    if let Some((index, input)) = tab {
        state.overlay = OverlayState::RenameWindow { index, input };
    }
}

fn query_terminal_size() -> (u16, u16) {
    match crossterm::terminal::size() {
        Ok((cols, rows)) if cols > 0 && rows > 0 => (cols, rows),
        Ok((cols, rows)) => {
            tracing::warn!(
                cols,
                rows,
                "terminal reported zero dimension; falling back to 80x24"
            );
            (80, 24)
        }
        Err(err) => {
            tracing::warn!(error = %err, "failed to query terminal size; falling back to 80x24");
            (80, 24)
        }
    }
}

fn toggle_mouse_capture(state: &mut ClientViewState, now: Instant) {
    state.mouse_enabled = !state.mouse_enabled;
    let res = if state.mouse_enabled {
        execute!(io::stdout(), EnableMouseCapture)
    } else {
        execute!(io::stdout(), DisableMouseCapture)
    };
    if let Err(err) = res {
        tracing::warn!(error = %err, "failed to toggle mouse capture");
    }
    let msg = if state.mouse_enabled {
        "Mouse capture: ON"
    } else {
        "Mouse capture: OFF"
    };
    state.push_toast(ToastLevel::Info, msg, now);
}

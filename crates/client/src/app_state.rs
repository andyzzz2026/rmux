//! Client-side view state synchronized strictly from [`ServerMsg`] events.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rmux_protocol::{
    BorderInfo, PaneId, PaneLayoutInfo, PaneModeFlags, ServerMsg, SessionSummary, StyledLine,
    TabSummary, ToastLevel,
};

/// Default lifetime of transient toast notifications.
pub const DEFAULT_TOAST_DURATION: Duration = Duration::from_secs(3);

/// Runtime options passed to [`crate::run_client`].
#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// Target session name on the server (`None` defaults to `"default"`).
    pub session_name: Option<String>,
    /// Explicit Unix socket path (`None` resolves via `rmux_common::resolve_socket_path`).
    pub socket_path: Option<PathBuf>,
    /// Create the session (and auto-spawn the server daemon) if missing.
    pub create_if_missing: bool,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            session_name: None,
            socket_path: None,
            create_if_missing: true,
        }
    }
}

/// Latest rendered frame data for a single pane.
#[derive(Debug, Clone, Default)]
pub struct PaneRenderState {
    pub lines: Vec<StyledLine>,
    pub cursor: Option<(u16, u16)>,
    pub scroll_offset: usize,
    pub scrollback_len: usize,
    pub modes: PaneModeFlags,
    pub title: Option<String>,
}

/// Transient toast notification rendered as a small overlay.
#[derive(Debug, Clone)]
pub struct ToastState {
    pub level: ToastLevel,
    pub message: String,
    pub expires_at: Instant,
}

/// Currently active modal popup overlay, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum OverlayState {
    #[default]
    None,
    SessionPicker {
        sessions: Vec<SessionSummary>,
        selected: usize,
    },
    RenameWindow {
        index: usize,
        input: String,
    },
    ConfirmClosePane {
        pane_id: PaneId,
    },
}

/// Complete client view state rendered by the `ratatui` UI components.
#[derive(Debug, Clone)]
pub struct ClientViewState {
    pub session_name: String,
    pub tabs: Vec<TabSummary>,
    pub panes: Vec<PaneLayoutInfo>,
    pub borders: Vec<BorderInfo>,
    pub pane_frames: HashMap<PaneId, PaneRenderState>,
    pub mouse_enabled: bool,
    pub command_mode: bool,
    pub toast: Option<ToastState>,
    pub overlay: OverlayState,
    pub clock_text: Option<String>,
}

impl Default for ClientViewState {
    fn default() -> Self {
        Self {
            session_name: "default".to_string(),
            tabs: Vec::new(),
            panes: Vec::new(),
            borders: Vec::new(),
            pane_frames: HashMap::new(),
            mouse_enabled: true,
            command_mode: false,
            toast: None,
            overlay: OverlayState::None,
            clock_text: current_clock_hhmm(),
        }
    }
}

impl ClientViewState {
    /// Creates a new view state with the given initial session name and mouse preference.
    pub fn new(session_name: impl Into<String>, mouse_enabled: bool) -> Self {
        Self {
            session_name: session_name.into(),
            mouse_enabled,
            ..Self::default()
        }
    }

    /// Updates the cached `HH:MM` clock string using local system time.
    pub fn refresh_clock(&mut self) {
        self.clock_text = current_clock_hhmm();
    }

    /// Shows a transient toast notification.
    pub fn push_toast(&mut self, level: ToastLevel, message: impl Into<String>, now: Instant) {
        self.toast = Some(ToastState {
            level,
            message: message.into(),
            expires_at: now + DEFAULT_TOAST_DURATION,
        });
    }

    /// Clears the active toast if its expiry time has elapsed.
    pub fn expire_toast(&mut self, now: Instant) {
        if let Some(toast) = &self.toast {
            if now >= toast.expires_at {
                self.toast = None;
            }
        }
    }

    /// Returns the ID of the currently focused pane, if any.
    pub fn focused_pane_id(&self) -> Option<PaneId> {
        self.panes.iter().find(|p| p.focused).map(|p| p.pane_id)
    }

    /// Returns the active [`PaneModeFlags`] of the currently focused pane.
    pub fn focused_pane_modes(&self) -> PaneModeFlags {
        let Some(pane_id) = self.focused_pane_id() else {
            return PaneModeFlags::default();
        };
        self.pane_frames
            .get(&pane_id)
            .map(|f| f.modes)
            .or_else(|| {
                self.panes
                    .iter()
                    .find(|p| p.pane_id == pane_id)
                    .map(|p| p.modes)
            })
            .unwrap_or_default()
    }

    /// Returns `(index, name)` of the currently active tab, if any.
    pub fn active_tab(&self) -> Option<(usize, &str)> {
        self.tabs
            .iter()
            .find(|t| t.active)
            .map(|t| (t.index, t.name.as_str()))
    }

    /// Applies an incoming [`ServerMsg`] to this view state.
    pub fn apply_server_msg(&mut self, msg: ServerMsg, now: Instant) {
        match msg {
            ServerMsg::HelloAck { session_name, .. } => {
                self.session_name = session_name;
            }
            ServerMsg::LayoutUpdate {
                session_name,
                tabs,
                panes,
                borders,
            } => {
                self.session_name = session_name;
                self.tabs = tabs;
                self.pane_frames
                    .retain(|id, _| panes.iter().any(|p| p.pane_id == *id));
                self.panes = panes;
                self.borders = borders;
            }
            ServerMsg::PaneFrame {
                pane_id,
                lines,
                cursor,
                scroll_offset,
                scrollback_len,
                modes,
                title,
            } => {
                if let Some(pane) = self.panes.iter_mut().find(|p| p.pane_id == pane_id) {
                    pane.scroll_offset = scroll_offset;
                    pane.scrollback_len = scrollback_len;
                    pane.modes = modes;
                    if let Some(ref t) = title {
                        pane.title = t.clone();
                    }
                }
                self.pane_frames.insert(
                    pane_id,
                    PaneRenderState {
                        lines,
                        cursor,
                        scroll_offset,
                        scrollback_len,
                        modes,
                        title,
                    },
                );
            }
            ServerMsg::SessionList { sessions } => {
                if let OverlayState::SessionPicker { selected, .. } = &self.overlay {
                    let clamped = (*selected).min(sessions.len().saturating_sub(1));
                    self.overlay = OverlayState::SessionPicker {
                        sessions,
                        selected: clamped,
                    };
                }
            }
            ServerMsg::ConfirmClosePane { pane_id } => {
                self.overlay = OverlayState::ConfirmClosePane { pane_id };
            }
            ServerMsg::Toast { level, message } => {
                self.push_toast(level, message, now);
            }
            ServerMsg::Error { message } => {
                self.push_toast(ToastLevel::Error, message, now);
            }
            ServerMsg::SessionKilled { .. }
            | ServerMsg::ClipboardCopy { .. }
            | ServerMsg::Detached { .. } => {}
        }
    }
}

/// Formats the current local time as `HH:MM` via `libc::localtime_r`.
fn current_clock_hhmm() -> Option<String> {
    #[cfg(unix)]
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 {
            return None;
        }
        let mut tm = std::mem::zeroed::<libc::tm>();
        if libc::localtime_r(&now, &mut tm).is_null() {
            return None;
        }
        Some(format!("{:02}:{:02}", tm.tm_hour, tm.tm_min))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

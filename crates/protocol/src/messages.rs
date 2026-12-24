//! Client-to-server and server-to-client protocol messages.

use serde::{Deserialize, Serialize};

use crate::ids::{BorderId, ClientId, PaneId, SessionId};
use crate::types::{
    BorderInfo, FocusDir, PaneLayoutInfo, PaneModeFlags, SessionSummary, SplitDir, StyledLine,
    TabSummary, ToastLevel,
};

/// Wire protocol version checked during the client/server handshake.
pub const PROTOCOL_VERSION: u16 = 2;

/// Messages sent from the client to the server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    /// Initial handshake. If `session_name` is `None`, defaults to `"default"`.
    Hello {
        protocol_version: u16,
        session_name: Option<String>,
        create_if_missing: bool,
        cols: u16,
        rows: u16,
    },
    ListSessions,
    /// Raw input bytes for a pane. Specifying `pane_id` avoids multi-client focus races.
    Input {
        pane_id: Option<PaneId>,
        bytes: Vec<u8>,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    /// Scroll request with optional inner-rect-relative coordinates for SGR forwarding.
    Scroll {
        pane_id: Option<PaneId>,
        delta: i32,
        rel_col: Option<u16>,
        rel_row: Option<u16>,
    },
    ScrollToOffset {
        pane_id: PaneId,
        offset: usize,
    },
    SplitPane {
        pane_id: Option<PaneId>,
        direction: SplitDir,
    },
    ClosePane {
        pane_id: Option<PaneId>,
        force: bool,
    },
    FocusDirection {
        dir: FocusDir,
    },
    FocusPane {
        pane_id: PaneId,
    },
    /// Sets an absolute split ratio to avoid drift when dragging past bounds.
    SetSplitRatio {
        border_id: BorderId,
        ratio: f32,
    },
    /// Resizes the active border in `dir` by `delta_ratio` (e.g. `Alt+Shift+Arrow`).
    ResizeActiveBorder {
        dir: FocusDir,
        delta_ratio: f32,
    },
    NewWindow {
        name: Option<String>,
    },
    SwitchWindow {
        index: usize,
    },
    SwitchSession {
        name: String,
    },
    RenameWindow {
        index: usize,
        name: String,
    },
    /// Closes a window by index.
    CloseWindow {
        index: usize,
    },
    /// Toggles zoom (maximize/restore) for the specified or currently focused pane.
    ToggleZoom {
        pane_id: Option<PaneId>,
    },
    Detach,
    KillSession {
        name: String,
    },
}

/// Messages sent from the server to the client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    HelloAck {
        protocol_version: u16,
        session_id: SessionId,
        session_name: String,
        client_id: ClientId,
    },
    SessionList {
        sessions: Vec<SessionSummary>,
    },
    SessionKilled {
        name: String,
        existed: bool,
    },
    LayoutUpdate {
        session_name: String,
        tabs: Vec<TabSummary>,
        panes: Vec<PaneLayoutInfo>,
        borders: Vec<BorderInfo>,
    },
    PaneFrame {
        pane_id: PaneId,
        lines: Vec<StyledLine>,
        cursor: Option<(u16, u16)>,
        scroll_offset: usize,
        scrollback_len: usize,
        modes: PaneModeFlags,
        title: Option<String>,
    },
    /// Base64 payload already encoded by OSC 52 inside the PTY; client forwards verbatim.
    ClipboardCopy {
        data_base64: String,
    },
    /// Requests client confirmation before closing a busy pane when `force == false`.
    ConfirmClosePane {
        pane_id: PaneId,
    },
    Toast {
        level: ToastLevel,
        message: String,
    },
    Detached {
        reason: Option<String>,
    },
    Error {
        message: String,
    },
}

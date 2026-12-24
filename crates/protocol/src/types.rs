//! Pure wire DTOs for layout geometry, terminal mode flags, and styled pane frames.

use serde::{Deserialize, Serialize};

use crate::ids::{BorderId, PaneId, SessionId, WindowId};

/// Direction along which a pane or container is split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SplitDir {
    /// Split left and right (vertical divider).
    Vertical,
    /// Split top and bottom (horizontal divider).
    Horizontal,
}

/// Cardinal direction for moving focus or resizing an active border.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FocusDir {
    Up,
    Down,
    Left,
    Right,
}

/// Terminal grid rectangle in 0-indexed character cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

/// Terminal mouse tracking mode reported by the child PTY parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MouseProtocolMode {
    #[default]
    None,
    Press,
    PressRelease,
    ButtonMotion,
    AnyMotion,
}

/// Terminal mouse event encoding reported by the child PTY parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum MouseProtocolEncoding {
    #[default]
    Default,
    Utf8,
    Sgr,
}

/// Terminal mode flags relevant to client input encoding and mouse handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct PaneModeFlags {
    pub is_alt_screen: bool,
    pub mouse_mode: MouseProtocolMode,
    pub mouse_encoding: MouseProtocolEncoding,
    pub application_cursor: bool,
    pub bracketed_paste: bool,
}

/// Pure wire representation of a terminal cell color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub enum CellColor {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

/// Pure wire representation of terminal text style attributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
pub struct CellAttrs {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

/// Contiguous run of terminal characters sharing identical color and style attributes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StyledSpan {
    pub text: String,
    pub fg: CellColor,
    pub bg: CellColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub inverse: bool,
}

impl StyledSpan {
    /// Returns the style attributes of this span as a [`CellAttrs`].
    pub fn attrs(&self) -> CellAttrs {
        CellAttrs {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            inverse: self.inverse,
        }
    }
}

/// Single rendered row of a pane encoded as run-length-styled spans.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StyledLine {
    pub spans: Vec<StyledSpan>,
}

/// Summary of a window (tab) shown in the top tab bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSummary {
    pub id: WindowId,
    pub index: usize,
    pub name: String,
    pub active: bool,
    pub pane_count: usize,
    pub zoomed: bool,
}

/// Summary of a server session returned by `SessionList`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: SessionId,
    pub name: String,
    pub window_count: usize,
    pub pane_count: usize,
    pub attached_clients: usize,
}

/// Geometry and runtime metadata of a visible pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneLayoutInfo {
    pub pane_id: PaneId,
    pub display_index: usize,
    pub outer_rect: Rect,
    pub inner_rect: Rect,
    pub title: String,
    pub focused: bool,
    pub scroll_offset: usize,
    pub scrollback_len: usize,
    pub modes: PaneModeFlags,
    pub is_busy: bool,
    pub zoomed: bool,
}

/// Geometry of a draggable border between two sibling split subtrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BorderInfo {
    pub id: BorderId,
    pub direction: SplitDir,
    /// Hit-test region (2 cols wide / 2 rows tall) straddling the shared edge.
    pub rect: Rect,
    /// Parent split node's outer area, used by the client to compute absolute ratio.
    pub parent_rect: Rect,
}

/// Severity level for transient toast notifications rendered by the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToastLevel {
    Info,
    Warning,
    Error,
}

//! Mouse hit-testing, border dragging, SGR/Normal app forwarding, and scrollbar interaction.

use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use rmux_protocol::{
    BorderId, ClientMsg, MouseProtocolEncoding, MouseProtocolMode, PaneId, SplitDir,
};

use crate::app_state::ClientViewState;
use crate::ui::layout_cache::{HitRegion, LayoutCache, UiAction};

/// Maximum delay between two left clicks on the same tab to trigger rename.
pub const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

/// Number of scroll lines sent per mouse wheel tick.
pub const WHEEL_SCROLL_LINES: i32 = 3;

/// Active drag interaction pinned to its originating target until `MouseEventKind::Up`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragState {
    /// Dragging a divider border between two split subtrees.
    Border {
        border_id: BorderId,
        dir: SplitDir,
        parent_rect: Rect,
    },
    /// Forwarding mouse press/drag/release events to a pane running an app with mouse tracking.
    AppMouse {
        pane_id: PaneId,
        inner_rect: Rect,
        encoding: MouseProtocolEncoding,
    },
    /// Dragging a pane's right-border scrollbar thumb.
    Scrollbar {
        pane_id: PaneId,
        track_y: u16,
        track_len: u16,
        scrollback_len: usize,
    },
}

/// Action produced by handling a [`MouseEvent`].
#[derive(Debug, Clone, PartialEq)]
pub enum MouseOutcome {
    /// Send one or more protocol messages to the server.
    Send(Vec<ClientMsg>),
    /// Open the session picker overlay (caller should also send `ListSessions`).
    OpenSessionPicker,
    /// Open the rename window overlay for `index`.
    OpenRenameWindow { index: usize },
    /// Trigger a status bar UI action (reuses the same handler as keybindings).
    UiAction(UiAction),
    /// No action needed.
    None,
}

/// Stateful mouse controller for hit-testing, double-click detection, and drag tracking.
#[derive(Debug, Default)]
pub struct MouseController {
    drag_state: Option<DragState>,
    last_tab_click: Option<(usize, Instant)>,
}

impl MouseController {
    /// Creates a new idle [`MouseController`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the currently active drag state, if any.
    pub fn drag_state(&self) -> Option<DragState> {
        self.drag_state
    }

    /// Handles a `crossterm` [`MouseEvent`] against the current view state and hit cache.
    pub fn handle_mouse(
        &mut self,
        ev: MouseEvent,
        state: &ClientViewState,
        cache: &LayoutCache,
        now: Instant,
    ) -> MouseOutcome {
        match ev.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_left_down(ev.column, ev.row, state, cache, now)
            }
            MouseEventKind::Drag(MouseButton::Left) => self.handle_left_drag(ev.column, ev.row),
            MouseEventKind::Up(MouseButton::Left) => self.handle_left_up(ev.column, ev.row),
            MouseEventKind::ScrollUp => {
                self.handle_scroll(ev.column, ev.row, -WHEEL_SCROLL_LINES, cache)
            }
            MouseEventKind::ScrollDown => {
                self.handle_scroll(ev.column, ev.row, WHEEL_SCROLL_LINES, cache)
            }
            _ => MouseOutcome::None,
        }
    }

    fn handle_left_down(
        &mut self,
        col: u16,
        row: u16,
        state: &ClientViewState,
        cache: &LayoutCache,
        now: Instant,
    ) -> MouseOutcome {
        let Some(region) = cache.hit_test(col, row) else {
            return MouseOutcome::None;
        };

        match region {
            HitRegion::SessionBadge { .. } => {
                self.last_tab_click = None;
                MouseOutcome::OpenSessionPicker
            }
            HitRegion::Tab { index, .. } => {
                let idx = *index;
                let is_double_click = self
                    .last_tab_click
                    .map(|(prev_idx, prev_at)| {
                        prev_idx == idx && now.duration_since(prev_at) < DOUBLE_CLICK_WINDOW
                    })
                    .unwrap_or(false);

                if is_double_click {
                    self.last_tab_click = None;
                    MouseOutcome::OpenRenameWindow { index: idx }
                } else {
                    self.last_tab_click = Some((idx, now));
                    MouseOutcome::Send(vec![ClientMsg::SwitchWindow { index: idx }])
                }
            }
            HitRegion::NewTabBtn { .. } => {
                self.last_tab_click = None;
                MouseOutcome::Send(vec![ClientMsg::NewWindow { name: None }])
            }
            HitRegion::StatusBtn { action, .. } => {
                self.last_tab_click = None;
                MouseOutcome::UiAction(*action)
            }
            HitRegion::Border {
                id,
                dir,
                parent_rect,
                ..
            } => {
                self.last_tab_click = None;
                self.drag_state = Some(DragState::Border {
                    border_id: *id,
                    dir: *dir,
                    parent_rect: *parent_rect,
                });
                MouseOutcome::None
            }
            HitRegion::Pane {
                id,
                outer_rect,
                inner_rect,
            } => {
                self.last_tab_click = None;
                let pane_id = *id;
                let outer = *outer_rect;
                let inner = *inner_rect;

                let pane_info = state.panes.iter().find(|p| p.pane_id == pane_id);
                let frame_state = state.pane_frames.get(&pane_id);

                let scrollback_len = frame_state
                    .map(|f| f.scrollback_len)
                    .or_else(|| pane_info.map(|p| p.scrollback_len))
                    .unwrap_or(0);
                let scroll_offset = frame_state
                    .map(|f| f.scroll_offset)
                    .or_else(|| pane_info.map(|p| p.scroll_offset))
                    .unwrap_or(0);

                // Check direct click on the right-border scrollbar track when visible.
                if scrollback_len > 0
                    && scroll_offset > 0
                    && outer.width >= 2
                    && inner.height > 0
                    && col == outer.x.saturating_add(outer.width.saturating_sub(1))
                    && row >= inner.y
                    && row < inner.y.saturating_add(inner.height)
                {
                    let offset =
                        scrollbar_row_to_offset(row, inner.y, inner.height, scrollback_len);
                    self.drag_state = Some(DragState::Scrollbar {
                        pane_id,
                        track_y: inner.y,
                        track_len: inner.height,
                        scrollback_len,
                    });
                    return MouseOutcome::Send(vec![ClientMsg::ScrollToOffset { pane_id, offset }]);
                }

                let mut msgs = Vec::new();
                if let Some(info) = pane_info {
                    if !info.focused {
                        msgs.push(ClientMsg::FocusPane { pane_id });
                    }
                }

                let modes = frame_state
                    .map(|f| f.modes)
                    .or_else(|| pane_info.map(|p| p.modes))
                    .unwrap_or_default();

                if modes.mouse_mode != MouseProtocolMode::None && point_in_rect(col, row, inner) {
                    let (rel_col, rel_row) = clamp_rel_1based(col, row, inner);
                    let bytes =
                        encode_mouse_event(0, rel_col, rel_row, false, modes.mouse_encoding);
                    msgs.push(ClientMsg::Input {
                        pane_id: Some(pane_id),
                        bytes,
                    });
                    self.drag_state = Some(DragState::AppMouse {
                        pane_id,
                        inner_rect: inner,
                        encoding: modes.mouse_encoding,
                    });
                }

                if msgs.is_empty() {
                    MouseOutcome::None
                } else {
                    MouseOutcome::Send(msgs)
                }
            }
        }
    }

    fn handle_left_drag(&mut self, col: u16, row: u16) -> MouseOutcome {
        match self.drag_state {
            Some(DragState::Border {
                border_id,
                dir,
                parent_rect,
            }) => {
                let ratio = compute_border_ratio(dir, parent_rect, col, row);
                MouseOutcome::Send(vec![ClientMsg::SetSplitRatio { border_id, ratio }])
            }
            Some(DragState::AppMouse {
                pane_id,
                inner_rect,
                encoding,
            }) => {
                let (rel_col, rel_row) = clamp_rel_1based(col, row, inner_rect);
                let bytes = encode_mouse_event(32, rel_col, rel_row, false, encoding);
                MouseOutcome::Send(vec![ClientMsg::Input {
                    pane_id: Some(pane_id),
                    bytes,
                }])
            }
            Some(DragState::Scrollbar {
                pane_id,
                track_y,
                track_len,
                scrollback_len,
            }) => {
                let offset = scrollbar_row_to_offset(row, track_y, track_len, scrollback_len);
                MouseOutcome::Send(vec![ClientMsg::ScrollToOffset { pane_id, offset }])
            }
            None => MouseOutcome::None,
        }
    }

    fn handle_left_up(&mut self, col: u16, row: u16) -> MouseOutcome {
        let prev = self.drag_state.take();
        if let Some(DragState::AppMouse {
            pane_id,
            inner_rect,
            encoding,
        }) = prev
        {
            let (rel_col, rel_row) = clamp_rel_1based(col, row, inner_rect);
            let bytes = encode_mouse_event(0, rel_col, rel_row, true, encoding);
            return MouseOutcome::Send(vec![ClientMsg::Input {
                pane_id: Some(pane_id),
                bytes,
            }]);
        }
        MouseOutcome::None
    }

    fn handle_scroll(&self, col: u16, row: u16, delta: i32, cache: &LayoutCache) -> MouseOutcome {
        // Prefer the topmost pane region directly so scrolling over a border edge still targets a pane.
        let pane_region = cache.regions().iter().rev().find_map(|r| match r {
            HitRegion::Pane {
                id,
                outer_rect,
                inner_rect,
            } if point_in_rect(col, row, *outer_rect) => Some((*id, *inner_rect)),
            _ => None,
        });

        let Some((pane_id, inner)) = pane_region else {
            return MouseOutcome::None;
        };

        let (rel_col, rel_row) = if point_in_rect(col, row, inner) {
            (
                Some(col.saturating_sub(inner.x)),
                Some(row.saturating_sub(inner.y)),
            )
        } else {
            (None, None)
        };

        MouseOutcome::Send(vec![ClientMsg::Scroll {
            pane_id: Some(pane_id),
            delta,
            rel_col,
            rel_row,
        }])
    }
}

/// Computes an absolute split ratio clamped to `0.15..=0.85` from cursor coordinates
/// inside the split node's `parent_rect`.
pub fn compute_border_ratio(dir: SplitDir, parent_rect: Rect, col: u16, row: u16) -> f32 {
    let raw = match dir {
        SplitDir::Vertical => {
            if parent_rect.width == 0 {
                return 0.5;
            }
            let rel = col as f32 - parent_rect.x as f32;
            rel / parent_rect.width as f32
        }
        SplitDir::Horizontal => {
            if parent_rect.height == 0 {
                return 0.5;
            }
            let rel = row as f32 - parent_rect.y as f32;
            rel / parent_rect.height as f32
        }
    };
    raw.clamp(0.15, 0.85)
}

/// Encodes a mouse event for a child PTY app using the active [`MouseProtocolEncoding`].
///
/// `col` and `row` are 1-based coordinates relative to the pane's `inner_rect`.
pub fn encode_mouse_event(
    button: u8,
    col: u16,
    row: u16,
    release: bool,
    encoding: MouseProtocolEncoding,
) -> Vec<u8> {
    match encoding {
        MouseProtocolEncoding::Sgr => {
            let suffix = if release { 'm' } else { 'M' };
            format!("\x1b[<{button};{col};{row}{suffix}").into_bytes()
        }
        MouseProtocolEncoding::Default => {
            let cb = if release { 3u8 } else { button }.saturating_add(32);
            let cx = col.clamp(1, 223) as u8 + 32;
            let cy = row.clamp(1, 223) as u8 + 32;
            vec![0x1b, b'[', b'M', cb, cx, cy]
        }
        MouseProtocolEncoding::Utf8 => {
            let cb = if release { 3u8 } else { button }.saturating_add(32);
            let mut out = vec![0x1b, b'[', b'M', cb];
            push_utf8_coord(&mut out, col);
            push_utf8_coord(&mut out, row);
            out
        }
    }
}

fn push_utf8_coord(out: &mut Vec<u8>, coord: u16) {
    let val = u32::from(coord.clamp(1, 2015)) + 32;
    if let Some(ch) = char::from_u32(val) {
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }
}

fn point_in_rect(col: u16, row: u16, rect: Rect) -> bool {
    col >= rect.x
        && col < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

fn clamp_rel_1based(col: u16, row: u16, inner: Rect) -> (u16, u16) {
    if inner.width == 0 || inner.height == 0 {
        return (1, 1);
    }
    let max_x = inner.x.saturating_add(inner.width.saturating_sub(1));
    let max_y = inner.y.saturating_add(inner.height.saturating_sub(1));
    let clamped_col = col.clamp(inner.x, max_x);
    let clamped_row = row.clamp(inner.y, max_y);
    (
        clamped_col.saturating_sub(inner.x) + 1,
        clamped_row.saturating_sub(inner.y) + 1,
    )
}

/// Inverse of `pane_view::scrollbar_thumb_row`:
/// top row -> `scrollback_len`, bottom row -> `0`.
fn scrollbar_row_to_offset(row: u16, track_y: u16, track_len: u16, scrollback_len: usize) -> usize {
    if track_len <= 1 || scrollback_len == 0 {
        return 0;
    }
    let rel = row.saturating_sub(track_y).min(track_len.saturating_sub(1)) as usize;
    let max_rel = (track_len - 1) as usize;
    scrollback_len * (max_rel - rel) / max_rel
}

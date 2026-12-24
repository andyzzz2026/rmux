//! Domain models for windows (tabs) and sessions.

use rmux_protocol::{
    BorderId, FocusDir, PaneId, PaneModeFlags, Rect, SessionId, SplitDir, TabSummary, WindowId,
};
use serde::{Deserialize, Serialize};

use crate::layout_tree::{inner_rect, LayoutNode, RemoveResult};

/// Runtime metadata supplied by the server layer when building a `LayoutUpdate` snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PaneMetadata {
    pub title: String,
    pub scroll_offset: usize,
    pub scrollback_len: usize,
    pub modes: PaneModeFlags,
    pub is_busy: bool,
}

/// Domain model representing a single window (tab) containing one layout tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowModel {
    pub id: WindowId,
    pub name: String,
    pub layout: LayoutNode,
    pub active_pane: PaneId,
    /// Pane currently maximized to occupy the entire window workspace, if any.
    pub zoomed_pane: Option<PaneId>,
    /// Stable creation/display order used for `display_index` (`1..=N`) and pane cycling.
    pub pane_order: Vec<PaneId>,
}

impl WindowModel {
    /// Creates a new window containing a single pane.
    pub fn new(id: WindowId, name: impl Into<String>, initial_pane: PaneId) -> Self {
        Self {
            id,
            name: name.into(),
            layout: LayoutNode::leaf(initial_pane),
            active_pane: initial_pane,
            zoomed_pane: None,
            pane_order: vec![initial_pane],
        }
    }

    /// Number of panes currently inside this window.
    pub fn pane_count(&self) -> usize {
        self.pane_order.len()
    }

    /// Returns `true` if `pane_id` belongs to this window.
    pub fn contains_pane(&self, pane_id: PaneId) -> bool {
        self.pane_order.contains(&pane_id)
    }

    /// Returns the 1-based display index of `pane_id` within this window.
    pub fn display_index(&self, pane_id: PaneId) -> Option<usize> {
        self.pane_order
            .iter()
            .position(|&id| id == pane_id)
            .map(|idx| idx + 1)
    }

    /// Splits `target` pane, adds `new_pane` to `pane_order`, and moves focus to `new_pane`.
    pub fn split_pane(
        &mut self,
        target: PaneId,
        new_pane: PaneId,
        dir: SplitDir,
        border_id: BorderId,
    ) -> bool {
        if self.layout.split_pane(target, new_pane, dir, border_id) {
            self.pane_order.push(new_pane);
            self.active_pane = new_pane;
            self.zoomed_pane = None;
            true
        } else {
            false
        }
    }

    /// Removes `target` from this window's layout and `pane_order`.
    pub fn remove_pane(&mut self, target: PaneId) -> RemoveResult {
        let result = self.layout.remove_pane(target);
        match result {
            RemoveResult::Focused(next_focus) => {
                self.pane_order.retain(|&id| id != target);
                if self.active_pane == target || !self.pane_order.contains(&self.active_pane) {
                    self.active_pane = next_focus;
                }
                if self.zoomed_pane == Some(target) || self.pane_order.len() <= 1 {
                    self.zoomed_pane = None;
                }
                RemoveResult::Focused(self.active_pane)
            }
            RemoveResult::WindowEmpty => {
                self.pane_order.clear();
                self.zoomed_pane = None;
                RemoveResult::WindowEmpty
            }
            RemoveResult::NotFound => RemoveResult::NotFound,
        }
    }

    /// Sets `active_pane` if `pane_id` belongs to this window.
    pub fn set_active_pane(&mut self, pane_id: PaneId) -> bool {
        if self.contains_pane(pane_id) {
            if self.zoomed_pane.is_some() && self.zoomed_pane != Some(pane_id) {
                self.zoomed_pane = None;
            }
            self.active_pane = pane_id;
            true
        } else {
            false
        }
    }

    /// Toggles zoom (maximize/restore) for `pane_id`.
    ///
    /// Returns the resulting zoomed pane ID (`Some` when zoomed, `None` when unzoomed).
    pub fn toggle_zoom(&mut self, pane_id: PaneId) -> Option<PaneId> {
        if !self.contains_pane(pane_id) {
            return self.zoomed_pane;
        }
        if self.zoomed_pane == Some(pane_id) {
            self.zoomed_pane = None;
        } else {
            self.active_pane = pane_id;
            self.zoomed_pane = Some(pane_id);
        }
        self.zoomed_pane
    }

    /// Clears any active zoom state for this window.
    pub fn clear_zoom(&mut self) {
        self.zoomed_pane = None;
    }

    /// Computes visible pane rectangles and draggable borders, respecting `zoomed_pane`.
    pub fn compute_rects(
        &self,
        area: Rect,
    ) -> (Vec<(PaneId, Rect, Rect)>, Vec<rmux_protocol::BorderInfo>) {
        if let Some(zoomed_id) = self.zoomed_pane {
            if self.contains_pane(zoomed_id) {
                return (vec![(zoomed_id, area, inner_rect(area))], Vec::new());
            }
        }
        self.layout.compute_rects(area)
    }

    /// Moves focus to the next pane in `pane_order`, wrapping around.
    pub fn cycle_pane(&mut self) -> PaneId {
        if self.pane_order.is_empty() {
            return self.active_pane;
        }
        let next_idx = self
            .pane_order
            .iter()
            .position(|&id| id == self.active_pane)
            .map(|idx| (idx + 1) % self.pane_order.len())
            .unwrap_or(0);
        self.active_pane = self.pane_order[next_idx];
        self.active_pane
    }

    /// Moves focus to the neighboring pane in `dir`, returning the newly focused pane if changed.
    pub fn focus_direction(&mut self, area: Rect, dir: FocusDir) -> Option<PaneId> {
        if self.zoomed_pane.is_some() {
            return None;
        }
        let neighbor = self.layout.find_neighbor(area, self.active_pane, dir)?;
        self.active_pane = neighbor;
        Some(neighbor)
    }

    /// Produces a [`TabSummary`] DTO for this window.
    pub fn to_tab_summary(&self, index: usize, active: bool) -> TabSummary {
        TabSummary {
            id: self.id,
            index,
            name: self.name.clone(),
            active,
            pane_count: self.pane_count(),
            zoomed: self.zoomed_pane.is_some(),
        }
    }
}

/// Outcome of closing a window inside a [`SessionModel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseWindowResult {
    /// Window was closed and `active_window_idx` points to the new active window.
    Closed { active_window_idx: usize },
    /// The closed window was the last window in the session.
    SessionEmpty,
    /// Window index was out of bounds.
    OutOfBounds,
}

/// Domain model representing a session composed of ordered windows (tabs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionModel {
    pub id: SessionId,
    pub name: String,
    pub windows: Vec<WindowModel>,
    pub active_window_idx: usize,
}

impl SessionModel {
    /// Creates a new session with an initial window.
    pub fn new(id: SessionId, name: impl Into<String>, initial_window: WindowModel) -> Self {
        Self {
            id,
            name: name.into(),
            windows: vec![initial_window],
            active_window_idx: 0,
        }
    }

    /// Returns a reference to the currently active window.
    pub fn active_window(&self) -> Option<&WindowModel> {
        self.windows.get(self.active_window_idx)
    }

    /// Returns a mutable reference to the currently active window.
    pub fn active_window_mut(&mut self) -> Option<&mut WindowModel> {
        self.windows.get_mut(self.active_window_idx)
    }

    /// Total number of panes across all windows in this session.
    pub fn total_panes(&self) -> usize {
        self.windows.iter().map(WindowModel::pane_count).sum()
    }

    /// Appends a window, switches focus to it, and returns its index.
    pub fn add_window(&mut self, window: WindowModel) -> usize {
        self.windows.push(window);
        let idx = self.windows.len() - 1;
        self.active_window_idx = idx;
        idx
    }

    /// Switches active window to `index` if valid.
    pub fn switch_window(&mut self, index: usize) -> bool {
        if index < self.windows.len() {
            self.active_window_idx = index;
            true
        } else {
            false
        }
    }

    /// Renames the window at `index`.
    pub fn rename_window(&mut self, index: usize, name: impl Into<String>) -> bool {
        let Some(window) = self.windows.get_mut(index) else {
            return false;
        };
        window.name = name.into();
        true
    }

    /// Removes the window at `index`, adjusting `active_window_idx` safely.
    pub fn close_window(&mut self, index: usize) -> CloseWindowResult {
        if index >= self.windows.len() {
            return CloseWindowResult::OutOfBounds;
        }
        self.windows.remove(index);
        if self.windows.is_empty() {
            self.active_window_idx = 0;
            return CloseWindowResult::SessionEmpty;
        }
        if self.active_window_idx >= self.windows.len() {
            self.active_window_idx = self.windows.len() - 1;
        } else if index < self.active_window_idx {
            self.active_window_idx -= 1;
        }
        CloseWindowResult::Closed {
            active_window_idx: self.active_window_idx,
        }
    }

    /// Returns the index of the window containing `pane_id`, if any.
    pub fn find_pane_window_idx(&self, pane_id: PaneId) -> Option<usize> {
        self.windows.iter().position(|w| w.contains_pane(pane_id))
    }

    /// Collects [`TabSummary`] DTOs for all windows in this session.
    pub fn tab_summaries(&self) -> Vec<TabSummary> {
        self.windows
            .iter()
            .enumerate()
            .map(|(idx, window)| window.to_tab_summary(idx, idx == self.active_window_idx))
            .collect()
    }
}

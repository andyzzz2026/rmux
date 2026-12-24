//! Session lifecycle manager, ID generator, and `LayoutUpdate` snapshot builder.

use std::collections::BTreeMap;

use rmux_protocol::{
    BorderId, FocusDir, PaneId, PaneLayoutInfo, Rect, ServerMsg, SessionId, SessionSummary,
    SplitDir, WindowId, STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT,
};
use thiserror::Error;

use crate::layout_tree::RemoveResult;
use crate::session::{CloseWindowResult, PaneMetadata, SessionModel, WindowModel};

/// Errors returned by [`SessionManager`] operations.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoreError {
    #[error("session not found: {0:?}")]
    SessionNotFound(SessionId),
    #[error("session name already exists: {0}")]
    SessionAlreadyExists(String),
    #[error("window index out of bounds: {0}")]
    WindowOutOfBounds(usize),
    #[error("pane not found: {0:?}")]
    PaneNotFound(PaneId),
    #[error("border not found: {0:?}")]
    BorderNotFound(BorderId),
    #[error("session name cannot be empty")]
    EmptySessionName,
    #[error("window name cannot be empty")]
    EmptyWindowName,
}

/// Monotonic ID generator for sessions, windows, panes, and split borders.
#[derive(Debug, Clone)]
pub struct IdGenerator {
    next_session: u32,
    next_window: u32,
    next_pane: u32,
    next_border: u32,
}

impl Default for IdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl IdGenerator {
    /// Creates a new generator starting all IDs at `1`.
    pub fn new() -> Self {
        Self {
            next_session: 1,
            next_window: 1,
            next_pane: 1,
            next_border: 1,
        }
    }

    pub fn next_session_id(&mut self) -> SessionId {
        let id = SessionId(self.next_session);
        self.next_session += 1;
        id
    }

    pub fn next_window_id(&mut self) -> WindowId {
        let id = WindowId(self.next_window);
        self.next_window += 1;
        id
    }

    pub fn next_pane_id(&mut self) -> PaneId {
        let id = PaneId(self.next_pane);
        self.next_pane += 1;
        id
    }

    pub fn next_border_id(&mut self) -> BorderId {
        let id = BorderId(self.next_border);
        self.next_border += 1;
        id
    }
}

/// Outcome of closing a pane through [`SessionManager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClosePaneOutcome {
    /// Pane was closed and focus moved to `focused_pane`.
    Focused { focused_pane: PaneId },
    /// Pane was the last one in its window; the window was removed and another remains.
    WindowClosed { active_window_idx: usize },
    /// Pane was the last one in the last window; the session was removed.
    SessionClosed { session_id: SessionId },
    /// Target pane was not found in the session.
    NotFound,
}

/// Computes the drawable pane workspace area after reserving tab and status bars.
///
/// Safe for arbitrarily small terminal sizes (including `rows < 2`).
pub fn workspace_area(cols: u16, rows: u16) -> Rect {
    let y = TAB_BAR_HEIGHT.min(rows);
    let height = rows
        .saturating_sub(TAB_BAR_HEIGHT)
        .saturating_sub(STATUS_BAR_HEIGHT);
    Rect {
        x: 0,
        y,
        width: cols,
        height,
    }
}

/// Owns all active sessions and coordinates pure domain mutations.
#[derive(Debug, Default)]
pub struct SessionManager {
    sessions: BTreeMap<SessionId, SessionModel>,
    ids: IdGenerator,
}

impl SessionManager {
    /// Creates an empty [`SessionManager`].
    pub fn new() -> Self {
        Self {
            sessions: BTreeMap::new(),
            ids: IdGenerator::new(),
        }
    }

    /// Creates a new session with one default window and one initial pane.
    ///
    /// Returns `(session_id, window_id, pane_id)`.
    pub fn create_session(
        &mut self,
        name: impl Into<String>,
    ) -> Result<(SessionId, WindowId, PaneId), CoreError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(CoreError::EmptySessionName);
        }
        if self.find_session_id_by_name(&name).is_some() {
            return Err(CoreError::SessionAlreadyExists(name));
        }

        let session_id = self.ids.next_session_id();
        let window_id = self.ids.next_window_id();
        let pane_id = self.ids.next_pane_id();

        let window = WindowModel::new(window_id, "1", pane_id);
        let session = SessionModel::new(session_id, name, window);
        self.sessions.insert(session_id, session);
        Ok((session_id, window_id, pane_id))
    }

    /// Looks up a session ID by exact session name.
    pub fn find_session_id_by_name(&self, name: &str) -> Option<SessionId> {
        self.sessions
            .iter()
            .find(|(_, session)| session.name == name)
            .map(|(id, _)| *id)
    }

    /// Returns an immutable reference to a session by ID.
    pub fn get_session(&self, session_id: SessionId) -> Option<&SessionModel> {
        self.sessions.get(&session_id)
    }

    /// Returns a mutable reference to a session by ID.
    pub fn get_session_mut(&mut self, session_id: SessionId) -> Option<&mut SessionModel> {
        self.sessions.get_mut(&session_id)
    }

    /// Removes and returns a session by ID.
    pub fn remove_session(&mut self, session_id: SessionId) -> Option<SessionModel> {
        self.sessions.remove(&session_id)
    }

    /// Removes a session by name, returning the removed model if it existed.
    pub fn remove_session_by_name(&mut self, name: &str) -> Option<SessionModel> {
        let id = self.find_session_id_by_name(name)?;
        self.sessions.remove(&id)
    }

    /// Lists all sessions as [`SessionSummary`] DTOs.
    ///
    /// `attached_clients` provides the connected client count for each session.
    pub fn list_sessions<F>(&self, mut attached_clients: F) -> Vec<SessionSummary>
    where
        F: FnMut(SessionId) -> usize,
    {
        self.sessions
            .values()
            .map(|session| SessionSummary {
                id: session.id,
                name: session.name.clone(),
                window_count: session.windows.len(),
                pane_count: session.total_panes(),
                attached_clients: attached_clients(session.id),
            })
            .collect()
    }

    /// Creates a new window in `session_id` with a single initial pane and switches to it.
    pub fn new_window(
        &mut self,
        session_id: SessionId,
        name: Option<String>,
    ) -> Result<(usize, WindowId, PaneId), CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;

        let next_num = session.windows.len() + 1;
        let window_name = match name {
            Some(n) if !n.trim().is_empty() => n,
            Some(_) => return Err(CoreError::EmptyWindowName),
            None => next_num.to_string(),
        };

        let window_id = self.ids.next_window_id();
        let pane_id = self.ids.next_pane_id();
        let window = WindowModel::new(window_id, window_name, pane_id);
        let idx = session.add_window(window);
        Ok((idx, window_id, pane_id))
    }

    /// Switches the active window of `session_id`.
    pub fn switch_window(&mut self, session_id: SessionId, index: usize) -> Result<(), CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        if session.switch_window(index) {
            Ok(())
        } else {
            Err(CoreError::WindowOutOfBounds(index))
        }
    }

    /// Renames window `index` within `session_id`.
    pub fn rename_window(
        &mut self,
        session_id: SessionId,
        index: usize,
        name: impl Into<String>,
    ) -> Result<(), CoreError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(CoreError::EmptyWindowName);
        }
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        if session.rename_window(index, name) {
            Ok(())
        } else {
            Err(CoreError::WindowOutOfBounds(index))
        }
    }

    /// Closes window `index` in `session_id`. Removes the session if it becomes empty.
    pub fn close_window(
        &mut self,
        session_id: SessionId,
        index: usize,
    ) -> Result<CloseWindowResult, CoreError> {
        let result = {
            let session = self
                .sessions
                .get_mut(&session_id)
                .ok_or(CoreError::SessionNotFound(session_id))?;
            session.close_window(index)
        };
        match result {
            CloseWindowResult::SessionEmpty => {
                self.sessions.remove(&session_id);
                Ok(CloseWindowResult::SessionEmpty)
            }
            CloseWindowResult::OutOfBounds => Err(CoreError::WindowOutOfBounds(index)),
            other => Ok(other),
        }
    }

    /// Splits `target` (or the active pane if `None`) in `session_id`.
    pub fn split_pane(
        &mut self,
        session_id: SessionId,
        target: Option<PaneId>,
        dir: SplitDir,
    ) -> Result<(PaneId, BorderId), CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;

        let window_idx = match target {
            Some(pane_id) => session
                .find_pane_window_idx(pane_id)
                .ok_or(CoreError::PaneNotFound(pane_id))?,
            None => session.active_window_idx,
        };

        let window = session
            .windows
            .get_mut(window_idx)
            .ok_or(CoreError::WindowOutOfBounds(window_idx))?;
        let target_pane = target.unwrap_or(window.active_pane);
        let new_pane = self.ids.next_pane_id();
        let border_id = self.ids.next_border_id();

        if window.split_pane(target_pane, new_pane, dir, border_id) {
            session.active_window_idx = window_idx;
            Ok((new_pane, border_id))
        } else {
            Err(CoreError::PaneNotFound(target_pane))
        }
    }

    /// Closes `target` (or the active pane if `None`) in `session_id`.
    pub fn close_pane(
        &mut self,
        session_id: SessionId,
        target: Option<PaneId>,
    ) -> Result<ClosePaneOutcome, CoreError> {
        let (window_idx, remove_result) = {
            let session = self
                .sessions
                .get_mut(&session_id)
                .ok_or(CoreError::SessionNotFound(session_id))?;
            let window_idx = match target {
                Some(pane_id) => match session.find_pane_window_idx(pane_id) {
                    Some(idx) => idx,
                    None => return Ok(ClosePaneOutcome::NotFound),
                },
                None => session.active_window_idx,
            };
            let window = session
                .windows
                .get_mut(window_idx)
                .ok_or(CoreError::WindowOutOfBounds(window_idx))?;
            let pane_id = target.unwrap_or(window.active_pane);
            (window_idx, window.remove_pane(pane_id))
        };

        match remove_result {
            RemoveResult::Focused(focused_pane) => Ok(ClosePaneOutcome::Focused { focused_pane }),
            RemoveResult::NotFound => Ok(ClosePaneOutcome::NotFound),
            RemoveResult::WindowEmpty => {
                let close_res = self.close_window(session_id, window_idx)?;
                match close_res {
                    CloseWindowResult::Closed { active_window_idx } => {
                        Ok(ClosePaneOutcome::WindowClosed { active_window_idx })
                    }
                    CloseWindowResult::SessionEmpty => {
                        Ok(ClosePaneOutcome::SessionClosed { session_id })
                    }
                    CloseWindowResult::OutOfBounds => Err(CoreError::WindowOutOfBounds(window_idx)),
                }
            }
        }
    }

    /// Moves focus directly to `pane_id` inside `session_id` (switching window if needed).
    pub fn focus_pane(&mut self, session_id: SessionId, pane_id: PaneId) -> Result<(), CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let window_idx = session
            .find_pane_window_idx(pane_id)
            .ok_or(CoreError::PaneNotFound(pane_id))?;
        session.active_window_idx = window_idx;
        let window = &mut session.windows[window_idx];
        if window.set_active_pane(pane_id) {
            Ok(())
        } else {
            Err(CoreError::PaneNotFound(pane_id))
        }
    }

    /// Moves focus in the active window of `session_id` in cardinal direction `dir`.
    pub fn focus_direction(
        &mut self,
        session_id: SessionId,
        cols: u16,
        rows: u16,
        dir: FocusDir,
    ) -> Result<Option<PaneId>, CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let active_idx = session.active_window_idx;
        let window = session
            .active_window_mut()
            .ok_or(CoreError::WindowOutOfBounds(active_idx))?;
        let area = workspace_area(cols, rows);
        Ok(window.focus_direction(area, dir))
    }

    /// Sets the absolute split ratio of `border_id` in the active window of `session_id`.
    pub fn set_border_ratio(
        &mut self,
        session_id: SessionId,
        border_id: BorderId,
        ratio: f32,
    ) -> Result<(), CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let active_idx = session.active_window_idx;
        let window = session
            .active_window_mut()
            .ok_or(CoreError::WindowOutOfBounds(active_idx))?;
        if window.layout.set_border_ratio(border_id, ratio) {
            Ok(())
        } else {
            Err(CoreError::BorderNotFound(border_id))
        }
    }

    /// Resizes the nearest matching ancestor border of the active pane in `dir`.
    pub fn resize_active_border(
        &mut self,
        session_id: SessionId,
        dir: FocusDir,
        delta_ratio: f32,
    ) -> Result<Option<BorderId>, CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let active_idx = session.active_window_idx;
        let window = session
            .active_window_mut()
            .ok_or(CoreError::WindowOutOfBounds(active_idx))?;
        let Some(border_id) = window
            .layout
            .find_border_for_resize(window.active_pane, dir)
        else {
            return Ok(None);
        };
        if window.layout.adjust_border_ratio(border_id, delta_ratio) {
            Ok(Some(border_id))
        } else {
            Ok(None)
        }
    }

    /// Toggles zoom (maximize/restore) for `target` (or the active pane if `None`).
    ///
    /// Returns the resulting zoomed pane ID (`Some` when zoomed, `None` when unzoomed).
    pub fn toggle_zoom(
        &mut self,
        session_id: SessionId,
        target: Option<PaneId>,
    ) -> Result<Option<PaneId>, CoreError> {
        let session = self
            .sessions
            .get_mut(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let window_idx = match target {
            Some(pane_id) => session
                .find_pane_window_idx(pane_id)
                .ok_or(CoreError::PaneNotFound(pane_id))?,
            None => session.active_window_idx,
        };
        let window = session
            .windows
            .get_mut(window_idx)
            .ok_or(CoreError::WindowOutOfBounds(window_idx))?;
        let pane_id = target.unwrap_or(window.active_pane);
        if !window.contains_pane(pane_id) {
            return Err(CoreError::PaneNotFound(pane_id));
        }
        session.active_window_idx = window_idx;
        Ok(window.toggle_zoom(pane_id))
    }

    /// Builds a [`ServerMsg::LayoutUpdate`] snapshot for `session_id`.
    pub fn build_layout_update<F>(
        &self,
        session_id: SessionId,
        cols: u16,
        rows: u16,
        mut metadata_for: F,
    ) -> Result<ServerMsg, CoreError>
    where
        F: FnMut(PaneId) -> PaneMetadata,
    {
        let session = self
            .sessions
            .get(&session_id)
            .ok_or(CoreError::SessionNotFound(session_id))?;
        let window = session
            .active_window()
            .ok_or(CoreError::WindowOutOfBounds(session.active_window_idx))?;

        let area = workspace_area(cols, rows);
        let (rects, borders) = window.compute_rects(area);

        let panes = rects
            .into_iter()
            .map(|(pane_id, outer_rect, inner_rect)| {
                let meta = metadata_for(pane_id);
                PaneLayoutInfo {
                    pane_id,
                    display_index: window.display_index(pane_id).unwrap_or(0),
                    outer_rect,
                    inner_rect,
                    title: meta.title,
                    focused: pane_id == window.active_pane,
                    scroll_offset: meta.scroll_offset,
                    scrollback_len: meta.scrollback_len,
                    modes: meta.modes,
                    is_busy: meta.is_busy,
                    zoomed: window.zoomed_pane == Some(pane_id),
                }
            })
            .collect();

        Ok(ServerMsg::LayoutUpdate {
            session_name: session.name.clone(),
            tabs: session.tab_summaries(),
            panes,
            borders,
        })
    }
}

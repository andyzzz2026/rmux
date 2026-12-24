//! Hit-region cache recorded during each UI render pass for mouse interaction.

use ratatui::layout::Rect;
use rmux_protocol::{BorderId, PaneId, SplitDir};

/// Action triggered by clicking a button on the bottom status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UiAction {
    NewTab,
    SplitVertical,
    SplitHorizontal,
    ClosePane,
    Detach,
    ToggleMouse,
}

/// Interactive region recorded for the most recently rendered frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitRegion {
    SessionBadge {
        rect: Rect,
    },
    Tab {
        index: usize,
        rect: Rect,
    },
    NewTabBtn {
        rect: Rect,
    },
    Pane {
        id: PaneId,
        outer_rect: Rect,
        inner_rect: Rect,
    },
    Border {
        id: BorderId,
        dir: SplitDir,
        rect: Rect,
        parent_rect: Rect,
    },
    StatusBtn {
        action: UiAction,
        rect: Rect,
    },
}

impl HitRegion {
    /// Returns the primary bounding rectangle for this hit region.
    pub fn rect(&self) -> Rect {
        match self {
            Self::SessionBadge { rect }
            | Self::Tab { rect, .. }
            | Self::NewTabBtn { rect }
            | Self::Border { rect, .. }
            | Self::StatusBtn { rect, .. } => *rect,
            Self::Pane { outer_rect, .. } => *outer_rect,
        }
    }
}

/// Stores the ordered list of clickable/draggable regions for the latest frame.
#[derive(Debug, Clone, Default)]
pub struct LayoutCache {
    regions: Vec<HitRegion>,
}

impl LayoutCache {
    /// Creates an empty hit-region cache.
    pub fn new() -> Self {
        Self {
            regions: Vec::new(),
        }
    }

    /// Clears all regions prior to rendering a new frame.
    pub fn clear(&mut self) {
        self.regions.clear();
    }

    /// Appends a hit region recorded during rendering.
    pub fn push(&mut self, region: HitRegion) {
        self.regions.push(region);
    }

    /// Returns all hit regions recorded for the latest frame.
    pub fn regions(&self) -> &[HitRegion] {
        &self.regions
    }

    /// Converts a protocol [`rmux_protocol::Rect`] to a `ratatui` [`Rect`].
    pub fn to_ratatui_rect(r: rmux_protocol::Rect) -> Rect {
        Rect::new(r.x, r.y, r.width, r.height)
    }

    /// Returns the topmost hit region containing `(col, row)`, if any.
    pub fn hit_test(&self, col: u16, row: u16) -> Option<&HitRegion> {
        self.regions.iter().rev().find(|region| {
            let r = region.rect();
            col >= r.x
                && col < r.x.saturating_add(r.width)
                && row >= r.y
                && row < r.y.saturating_add(r.height)
        })
    }
}

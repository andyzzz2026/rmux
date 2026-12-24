//! Layer 2 (Core Domain): Pure state management for `Session`, `Window`, `Pane`,
//! binary split `LayoutNode` tree, and `outer_rect`/`inner_rect` layout calculation.

pub mod layout_tree;
pub mod manager;
pub mod session;

pub use layout_tree::{
    inner_rect, LayoutNode, RemoveResult, DEFAULT_SPLIT_RATIO, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO,
};
pub use manager::{workspace_area, ClosePaneOutcome, CoreError, IdGenerator, SessionManager};
pub use session::{CloseWindowResult, PaneMetadata, SessionModel, WindowModel};

//! Layer 1 (Protocol / IPC): Pure wire contract and async length-prefixed framing for `rmux`.

pub mod codec;
pub mod constants;
pub mod ids;
pub mod messages;
pub mod types;

pub use codec::{read_msg, write_msg, CodecError, MAX_FRAME_SIZE};
pub use constants::{
    MIN_PANE_OUTER_HEIGHT, MIN_PANE_OUTER_WIDTH, STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT,
};
pub use ids::{BorderId, ClientId, PaneId, SessionId, WindowId};
pub use messages::{ClientMsg, ServerMsg, PROTOCOL_VERSION};
pub use types::{
    BorderInfo, CellAttrs, CellColor, FocusDir, MouseProtocolEncoding, MouseProtocolMode,
    PaneLayoutInfo, PaneModeFlags, Rect, SessionSummary, SplitDir, StyledLine, StyledSpan,
    TabSummary, ToastLevel,
};

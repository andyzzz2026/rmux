//! Terminal engine: PTY lifecycle management, VT100 parsing, smart scrollback, and frame conversion.

pub mod pty_pane;
pub mod screen_convert;

pub use pty_pane::{
    measure_scrollback_len, EngineError, Osc52Scanner, PaneCallbacks, PaneEvent, PtyPane,
    PtySpawnOptions, MAX_OSC52_PAYLOAD_BYTES,
};
pub use screen_convert::{
    extract_frame_from_screen, extract_pane_frame, map_vt100_color, map_vt100_modes,
};

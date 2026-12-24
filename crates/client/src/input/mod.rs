//! Client-side input handling: configurable keymap, PTY encoding, mouse hit-testing, and OSC 52.

pub mod clipboard;
pub mod keymap;
pub mod mouse;
pub mod pty_encode;

pub use clipboard::{format_osc52, write_osc52};
pub use keymap::{KeyAction, KeyCombo, KeyMatch, Keymap};
pub use mouse::{
    compute_border_ratio, encode_mouse_event, DragState, MouseController, MouseOutcome,
};
pub use pty_encode::{encode_key_event, encode_paste};

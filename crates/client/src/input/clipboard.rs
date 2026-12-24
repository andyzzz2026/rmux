//! OSC 52 clipboard forwarding from server PTY output to the outer client terminal.

use std::io::{self, Write};

/// Formats an already-base64-encoded payload as an OSC 52 clipboard escape sequence.
///
/// The server already extracts and validates base64 directly from the child app's
/// OSC 52 sequence, so this function forwards the payload verbatim without re-encoding.
pub fn format_osc52(data_base64: &str) -> String {
    format!("\x1b]52;c;{data_base64}\x07")
}

/// Writes an OSC 52 clipboard escape sequence directly to `writer` and flushes it.
pub fn write_osc52<W: Write>(writer: &mut W, data_base64: &str) -> io::Result<()> {
    let seq = format_osc52(data_base64);
    writer.write_all(seq.as_bytes())?;
    writer.flush()
}

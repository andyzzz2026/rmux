//! Encodes `crossterm` key and paste events into PTY byte sequences respecting [`PaneModeFlags`].

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rmux_protocol::PaneModeFlags;

/// Encodes a [`KeyEvent`] into raw bytes for the child PTY according to `modes`.
///
/// Returns `None` for key-release events or unsupported key codes.
pub fn encode_key_event(key: KeyEvent, modes: PaneModeFlags) -> Option<Vec<u8>> {
    if key.kind == KeyEventKind::Release {
        return None;
    }

    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);

    let mut bytes = match key.code {
        KeyCode::Up => encode_cursor_key('A', modes.application_cursor, ctrl, alt, shift),
        KeyCode::Down => encode_cursor_key('B', modes.application_cursor, ctrl, alt, shift),
        KeyCode::Right => encode_cursor_key('C', modes.application_cursor, ctrl, alt, shift),
        KeyCode::Left => encode_cursor_key('D', modes.application_cursor, ctrl, alt, shift),
        KeyCode::Home => encode_cursor_key('H', modes.application_cursor, ctrl, alt, shift),
        KeyCode::End => encode_cursor_key('F', modes.application_cursor, ctrl, alt, shift),
        KeyCode::PageUp => b"\x1b[5~".to_vec(),
        KeyCode::PageDown => b"\x1b[6~".to_vec(),
        KeyCode::Insert => b"\x1b[2~".to_vec(),
        KeyCode::Delete => b"\x1b[3~".to_vec(),
        KeyCode::Enter => vec![b'\r'],
        KeyCode::Tab => {
            if shift {
                b"\x1b[Z".to_vec()
            } else {
                vec![b'\t']
            }
        }
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Backspace => {
            if alt {
                vec![0x1b, 0x7f]
            } else {
                vec![0x7f]
            }
        }
        KeyCode::Esc => vec![0x1b],
        KeyCode::F(n) => encode_function_key(n)?,
        KeyCode::Char(c) => {
            if ctrl {
                let b = encode_ctrl_char(c)?;
                if alt {
                    vec![0x1b, b]
                } else {
                    vec![b]
                }
            } else {
                let mut buf = [0u8; 4];
                let s = c.encode_utf8(&mut buf);
                if alt {
                    let mut out = Vec::with_capacity(1 + s.len());
                    out.push(0x1b);
                    out.extend_from_slice(s.as_bytes());
                    out
                } else {
                    s.as_bytes().to_vec()
                }
            }
        }
        _ => return None,
    };

    if bytes.is_empty() {
        return None;
    }

    // Ensure Vec isn't over-allocated unnecessarily? Keep simple.
    bytes.shrink_to_fit();
    Some(bytes)
}

/// Encodes pasted text, wrapping with bracketed-paste markers when enabled.
pub fn encode_paste(text: &str, modes: PaneModeFlags) -> Vec<u8> {
    if modes.bracketed_paste {
        let mut out = Vec::with_capacity(12 + text.len());
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(text.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        text.as_bytes().to_vec()
    }
}

fn encode_cursor_key(ch: char, app_cursor: bool, ctrl: bool, alt: bool, shift: bool) -> Vec<u8> {
    let mod_param =
        1u8 + if shift { 1 } else { 0 } + if alt { 2 } else { 0 } + if ctrl { 4 } else { 0 };
    if mod_param > 1 {
        format!("\x1b[1;{mod_param}{ch}").into_bytes()
    } else if app_cursor {
        format!("\x1bO{ch}").into_bytes()
    } else {
        format!("\x1b[{ch}").into_bytes()
    }
}

fn encode_function_key(n: u8) -> Option<Vec<u8>> {
    let seq: &[u8] = match n {
        1 => b"\x1bOP",
        2 => b"\x1bOQ",
        3 => b"\x1bOR",
        4 => b"\x1bOS",
        5 => b"\x1b[15~",
        6 => b"\x1b[17~",
        7 => b"\x1b[18~",
        8 => b"\x1b[19~",
        9 => b"\x1b[20~",
        10 => b"\x1b[21~",
        11 => b"\x1b[23~",
        12 => b"\x1b[24~",
        _ => return None,
    };
    Some(seq.to_vec())
}

fn encode_ctrl_char(c: char) -> Option<u8> {
    let b = match c {
        'a'..='z' => c as u8 - b'a' + 1,
        'A'..='Z' => c as u8 - b'A' + 1,
        '@' | ' ' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    };
    Some(b)
}

//! Converts a `vt100::Screen` into run-length-encoded `rmux_protocol::ServerMsg::PaneFrame`.

use rmux_protocol::{
    CellColor, MouseProtocolEncoding, MouseProtocolMode, PaneId, PaneModeFlags, ServerMsg,
    StyledLine, StyledSpan,
};

use crate::engine::pty_pane::PtyPane;

/// Extracts a complete [`ServerMsg::PaneFrame`] from a [`PtyPane`].
pub fn extract_pane_frame(pane: &mut PtyPane) -> ServerMsg {
    let pane_id = pane.pane_id();
    let scroll_offset = pane.scroll_offset();
    let scrollback_len = pane.scrollback_len();
    let title = Some(pane.title().to_string());
    let screen = pane.parser().screen();
    extract_frame_from_screen(pane_id, screen, scroll_offset, scrollback_len, title)
}

/// Converts a `vt100::Screen` directly into a [`ServerMsg::PaneFrame`].
///
/// Adjacent cells sharing identical foreground color, background color, and style attributes are
/// coalesced into a single [`StyledSpan`] to minimize wire bandwidth.
pub fn extract_frame_from_screen(
    pane_id: PaneId,
    screen: &vt100::Screen,
    scroll_offset: usize,
    scrollback_len: usize,
    title: Option<String>,
) -> ServerMsg {
    let (rows, cols) = screen.size();
    let mut lines = Vec::with_capacity(usize::from(rows));

    for row in 0..rows {
        let mut spans: Vec<StyledSpan> = Vec::new();
        let mut cur_text = String::new();
        let mut cur_style: Option<(CellColor, CellColor, bool, bool, bool, bool)> = None;

        for col in 0..cols {
            let Some(cell) = screen.cell(row, col) else {
                continue;
            };
            if cell.is_wide_continuation() {
                continue;
            }

            let fg = map_vt100_color(cell.fgcolor());
            let bg = map_vt100_color(cell.bgcolor());
            let bold = cell.bold();
            let italic = cell.italic();
            let underline = cell.underline();
            let inverse = cell.inverse();
            let style = (fg, bg, bold, italic, underline, inverse);

            let contents = cell.contents();
            let ch_str = if contents.is_empty() { " " } else { contents };

            if cur_style == Some(style) {
                cur_text.push_str(ch_str);
            } else {
                if let Some((pfg, pbg, pbold, pitalic, punderline, pinverse)) = cur_style {
                    spans.push(StyledSpan {
                        text: std::mem::take(&mut cur_text),
                        fg: pfg,
                        bg: pbg,
                        bold: pbold,
                        italic: pitalic,
                        underline: punderline,
                        inverse: pinverse,
                    });
                }
                cur_style = Some(style);
                cur_text.push_str(ch_str);
            }
        }

        if let Some((pfg, pbg, pbold, pitalic, punderline, pinverse)) = cur_style {
            spans.push(StyledSpan {
                text: cur_text,
                fg: pfg,
                bg: pbg,
                bold: pbold,
                italic: pitalic,
                underline: punderline,
                inverse: pinverse,
            });
        }

        lines.push(StyledLine { spans });
    }

    let cursor = if scroll_offset == 0 && !screen.hide_cursor() {
        let (row, col) = screen.cursor_position();
        Some((col, row))
    } else {
        None
    };

    ServerMsg::PaneFrame {
        pane_id,
        lines,
        cursor,
        scroll_offset,
        scrollback_len,
        modes: map_vt100_modes(screen),
        title,
    }
}

/// Maps a `vt100::Color` into the pure wire representation [`CellColor`].
pub fn map_vt100_color(color: vt100::Color) -> CellColor {
    match color {
        vt100::Color::Default => CellColor::Default,
        vt100::Color::Idx(idx) => CellColor::Indexed(idx),
        vt100::Color::Rgb(r, g, b) => CellColor::Rgb(r, g, b),
    }
}

/// Extracts [`PaneModeFlags`] from a `vt100::Screen`.
pub fn map_vt100_modes(screen: &vt100::Screen) -> PaneModeFlags {
    let mouse_mode = match screen.mouse_protocol_mode() {
        vt100::MouseProtocolMode::None => MouseProtocolMode::None,
        vt100::MouseProtocolMode::Press => MouseProtocolMode::Press,
        vt100::MouseProtocolMode::PressRelease => MouseProtocolMode::PressRelease,
        vt100::MouseProtocolMode::ButtonMotion => MouseProtocolMode::ButtonMotion,
        vt100::MouseProtocolMode::AnyMotion => MouseProtocolMode::AnyMotion,
    };

    let mouse_encoding = match screen.mouse_protocol_encoding() {
        vt100::MouseProtocolEncoding::Default => MouseProtocolEncoding::Default,
        vt100::MouseProtocolEncoding::Utf8 => MouseProtocolEncoding::Utf8,
        vt100::MouseProtocolEncoding::Sgr => MouseProtocolEncoding::Sgr,
    };

    PaneModeFlags {
        is_alt_screen: screen.alternate_screen(),
        mouse_mode,
        mouse_encoding,
        application_cursor: screen.application_cursor(),
        bracketed_paste: screen.bracketed_paste(),
    }
}

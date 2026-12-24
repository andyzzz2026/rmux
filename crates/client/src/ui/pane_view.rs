//! Pane workspace renderer: 1-cell borders, styled contents, scrollbars, and cursor.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rmux_protocol::{BorderInfo, PaneId, PaneLayoutInfo, StyledLine};

use crate::app_state::PaneRenderState;
use crate::theme::{ResolvedThemeMode, Theme};
use crate::ui::layout_cache::{HitRegion, LayoutCache};

/// Renders all panes in the active window, records pane/border hit regions,
/// and returns the absolute cursor position for the focused pane (if visible).
pub fn render_panes(
    area: Rect,
    buf: &mut Buffer,
    panes: &[PaneLayoutInfo],
    borders: &[BorderInfo],
    pane_frames: &HashMap<PaneId, PaneRenderState>,
    theme: &Theme,
    cache: &mut LayoutCache,
) -> Option<(u16, u16)> {
    let palette = &theme.palette;

    // Clear workspace background.
    let bg_style = Style::default().bg(palette.bg).fg(palette.fg);
    for y in area.y..area.y.saturating_add(area.height) {
        for x in area.x..area.x.saturating_add(area.width) {
            buf[(x, y)].set_char(' ').set_style(bg_style);
        }
    }

    let mut cursor_pos = None;

    for pane in panes {
        let outer = LayoutCache::to_ratatui_rect(pane.outer_rect);
        let inner = LayoutCache::to_ratatui_rect(pane.inner_rect);

        if outer.width == 0 || outer.height == 0 {
            continue;
        }

        let clipped_outer = clip_rect(outer, area);
        if clipped_outer.width == 0 || clipped_outer.height == 0 {
            continue;
        }

        let frame_state = pane_frames.get(&pane.pane_id);
        let scroll_offset = frame_state
            .map(|f| f.scroll_offset)
            .unwrap_or(pane.scroll_offset);
        let scrollback_len = frame_state
            .map(|f| f.scrollback_len)
            .unwrap_or(pane.scrollback_len);

        draw_pane_border(buf, clipped_outer, pane, scroll_offset, theme);

        // Render styled terminal lines inside `inner_rect`.
        let clipped_inner = clip_rect(inner, area);
        if let Some(fs) = frame_state {
            render_pane_lines(buf, clipped_inner, &fs.lines, theme);
        }

        // Draw scrollbar on the right border when scrolled back.
        if scrollback_len > 0 && scroll_offset > 0 && clipped_outer.width >= 2 {
            draw_scrollbar(
                buf,
                clipped_outer,
                clipped_inner,
                scroll_offset,
                scrollback_len,
                theme,
            );
        }

        // Record focused cursor position only when live (not scrolled back).
        if pane.focused && scroll_offset == 0 {
            if let Some((cx, cy)) = frame_state.and_then(|f| f.cursor) {
                let abs_x = clipped_inner.x.saturating_add(cx);
                let abs_y = clipped_inner.y.saturating_add(cy);
                if abs_x < clipped_inner.x.saturating_add(clipped_inner.width)
                    && abs_y < clipped_inner.y.saturating_add(clipped_inner.height)
                {
                    cursor_pos = Some((abs_x, abs_y));
                }
            }
        }

        cache.push(HitRegion::Pane {
            id: pane.pane_id,
            outer_rect: clipped_outer,
            inner_rect: clipped_inner,
        });
    }

    // Record draggable border hit regions directly from `BorderInfo`.
    for border in borders {
        cache.push(HitRegion::Border {
            id: border.id,
            dir: border.direction,
            rect: LayoutCache::to_ratatui_rect(border.rect),
            parent_rect: LayoutCache::to_ratatui_rect(border.parent_rect),
        });
    }

    cursor_pos
}

/// Computes the scrollbar thumb row offset relative to the top of the track.
///
/// Formula from Phase 6 spec:
/// - `scroll_offset == 0` -> bottom of track (`track_len - 1`)
/// - `scroll_offset == scrollback_len` -> top of track (`0`)
pub fn scrollbar_thumb_row(track_len: usize, scroll_offset: usize, scrollback_len: usize) -> usize {
    if track_len <= 1 || scrollback_len == 0 {
        return 0;
    }
    let clamped = scroll_offset.min(scrollback_len);
    (track_len - 1) * (scrollback_len - clamped) / scrollback_len
}

fn draw_pane_border(
    buf: &mut Buffer,
    outer: Rect,
    pane: &PaneLayoutInfo,
    scroll_offset: usize,
    theme: &Theme,
) {
    let palette = &theme.palette;
    let icons = &theme.icons;
    let border_fg = if pane.focused {
        palette.pane_border_focused
    } else {
        palette.pane_border_inactive
    };
    let border_style = Style::default().fg(border_fg).bg(palette.bg);

    let right = outer.x.saturating_add(outer.width.saturating_sub(1));
    let bottom = outer.y.saturating_add(outer.height.saturating_sub(1));

    // Top and bottom horizontal edges.
    for x in outer.x..=right {
        buf[(x, outer.y)]
            .set_char(icons.border_h)
            .set_style(border_style);
        if bottom > outer.y {
            buf[(x, bottom)]
                .set_char(icons.border_h)
                .set_style(border_style);
        }
    }

    // Left and right vertical edges.
    for y in outer.y..=bottom {
        buf[(outer.x, y)]
            .set_char(icons.border_v)
            .set_style(border_style);
        if right > outer.x {
            buf[(right, y)]
                .set_char(icons.border_v)
                .set_style(border_style);
        }
    }

    // Corners.
    buf[(outer.x, outer.y)]
        .set_char(icons.border_tl)
        .set_style(border_style);
    if right > outer.x {
        buf[(right, outer.y)]
            .set_char(icons.border_tr)
            .set_style(border_style);
    }
    if bottom > outer.y {
        buf[(outer.x, bottom)]
            .set_char(icons.border_bl)
            .set_style(border_style);
    }
    if right > outer.x && bottom > outer.y {
        buf[(right, bottom)]
            .set_char(icons.border_br)
            .set_style(border_style);
    }

    // Title centered on the top border.
    if outer.width <= 4 {
        return;
    }

    let base_title = format!("Pane {}: {}", pane.display_index, pane.title);
    let prefix = if icons.pane_prefix.is_empty() {
        String::new()
    } else {
        format!("{} ", icons.pane_prefix)
    };
    let suffix = if scroll_offset > 0 {
        if theme.mode == ResolvedThemeMode::MinimalAscii || icons.scroll_up.is_empty() {
            format!("  Scroll: -{scroll_offset}")
        } else {
            format!("  {} Scroll: -{scroll_offset}", icons.scroll_up)
        }
    } else if pane.zoomed {
        " (Zoomed)".to_string()
    } else if pane.focused {
        " (Focused)".to_string()
    } else {
        String::new()
    };

    let full_title = format!(" {prefix}{base_title}{suffix} ");
    let max_title_len = outer.width.saturating_sub(2) as usize;
    let display_title = truncate_str(&full_title, max_title_len);
    let title_w = display_title.chars().count() as u16;
    let start_x = outer.x + (outer.width.saturating_sub(title_w)) / 2;

    let title_style = if pane.focused {
        Style::default()
            .bg(palette.pane_title_focused_bg)
            .fg(palette.pane_title_focused_fg)
            .add_modifier(Modifier::BOLD)
    } else if scroll_offset > 0 {
        Style::default()
            .bg(palette.bg)
            .fg(palette.scroll_indicator_fg)
    } else {
        Style::default()
            .bg(palette.bg)
            .fg(palette.pane_title_inactive_fg)
    };

    for (i, ch) in display_title.chars().enumerate() {
        let tx = start_x.saturating_add(i as u16);
        if tx >= right {
            break;
        }
        buf[(tx, outer.y)].set_char(ch).set_style(title_style);
    }
}

fn draw_scrollbar(
    buf: &mut Buffer,
    outer: Rect,
    inner: Rect,
    scroll_offset: usize,
    scrollback_len: usize,
    theme: &Theme,
) {
    let track_len = inner.height as usize;
    if track_len == 0 {
        return;
    }
    let bar_x = outer.x.saturating_add(outer.width.saturating_sub(1));
    let thumb_idx = scrollbar_thumb_row(track_len, scroll_offset, scrollback_len);

    let track_style = Style::default()
        .fg(theme.palette.scrollbar_track_fg)
        .bg(theme.palette.bg);
    let thumb_style = Style::default()
        .fg(theme.palette.scrollbar_thumb_fg)
        .bg(theme.palette.bg);

    for row in 0..track_len {
        let y = inner.y.saturating_add(row as u16);
        let (symbol, style) = if row == thumb_idx {
            (theme.icons.scrollbar_thumb, thumb_style)
        } else {
            (theme.icons.scrollbar_track, track_style)
        };
        buf[(bar_x, y)].set_symbol(symbol).set_style(style);
    }
}

fn render_pane_lines(buf: &mut Buffer, inner: Rect, lines: &[StyledLine], theme: &Theme) {
    let right_limit = inner.x.saturating_add(inner.width);
    for (row_idx, line) in lines.iter().enumerate() {
        if row_idx >= inner.height as usize {
            break;
        }
        let y = inner.y.saturating_add(row_idx as u16);
        let mut x = inner.x;
        for span in &line.spans {
            let mut style = Style::default()
                .fg(theme.map_cell_color(span.fg))
                .bg(theme.map_cell_color(span.bg));
            if span.bold {
                style = style.add_modifier(Modifier::BOLD);
            }
            if span.italic {
                style = style.add_modifier(Modifier::ITALIC);
            }
            if span.underline {
                style = style.add_modifier(Modifier::UNDERLINED);
            }
            if span.inverse {
                style = style.add_modifier(Modifier::REVERSED);
            }
            for ch in span.text.chars() {
                if x >= right_limit {
                    break;
                }
                buf[(x, y)].set_char(ch).set_style(style);
                x = x.saturating_add(1);
            }
            if x >= right_limit {
                break;
            }
        }
    }
}

fn clip_rect(rect: Rect, bounds: Rect) -> Rect {
    let x1 = rect.x.max(bounds.x);
    let y1 = rect.y.max(bounds.y);
    let x2 = rect
        .x
        .saturating_add(rect.width)
        .min(bounds.x.saturating_add(bounds.width));
    let y2 = rect
        .y
        .saturating_add(rect.height)
        .min(bounds.y.saturating_add(bounds.height));
    Rect::new(x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('~');
    out
}

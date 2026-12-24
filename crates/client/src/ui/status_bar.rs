//! Bottom status bar (`STATUS_BAR_HEIGHT = 1`) with clickable shortcut pills.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::theme::Theme;
use crate::ui::layout_cache::{HitRegion, LayoutCache, UiAction};

/// Threshold below which the status bar switches to compact labels for `80×24` SSH terminals.
pub const COMPACT_STATUS_BAR_THRESHOLD: u16 = 100;

/// Renders the bottom status bar and records button [`HitRegion`]s.
///
/// When `command_mode` is `true` (after pressing the prefix key, default `Ctrl+B`),
/// the bar switches to an inline mnemonic menu so users never need to memorize shortcuts.
pub fn render_status_bar(
    area: Rect,
    buf: &mut Buffer,
    mouse_enabled: bool,
    command_mode: bool,
    theme: &Theme,
    cache: &mut LayoutCache,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let palette = &theme.palette;
    let base_style = Style::default().bg(palette.bar_bg).fg(palette.fg);

    // Clear bar background.
    for x in area.x..area.x.saturating_add(area.width) {
        buf[(x, area.y)].set_char(' ').set_style(base_style);
    }

    let right_edge = area.x.saturating_add(area.width);
    let compact = area.width < COMPACT_STATUS_BAR_THRESHOLD;

    // Reserve right side for the Mouse toggle indicator.
    let mouse_label = if compact {
        if mouse_enabled {
            "M:ON"
        } else {
            "M:OFF"
        }
    } else if theme.icons.session_dot.is_empty() {
        if mouse_enabled {
            " Mouse: ON "
        } else {
            " Mouse: OFF "
        }
    } else if mouse_enabled {
        " ● Mouse: ON "
    } else {
        " ● Mouse: OFF "
    };
    let mouse_w = mouse_label.chars().count() as u16;
    let mouse_x = right_edge.saturating_sub(mouse_w);
    let left_limit = mouse_x.saturating_sub(1);

    let mut x = area.x;
    if command_mode {
        let mode_badge = if compact { " CMD " } else { " COMMAND " };
        let b_w = write_str(
            buf,
            x,
            area.y,
            left_limit,
            mode_badge,
            Style::default()
                .bg(palette.btn_detach_bg)
                .fg(palette.btn_fg)
                .add_modifier(Modifier::BOLD),
        );
        x = x
            .saturating_add(b_w)
            .saturating_add(if compact { 1 } else { 2 });

        let cmd_items: [(&str, &str, Color, Option<UiAction>); 8] = if compact {
            [
                (
                    "[V]",
                    "SpV",
                    palette.btn_split_v_bg,
                    Some(UiAction::SplitVertical),
                ),
                (
                    "[H]",
                    "SpH",
                    palette.btn_split_h_bg,
                    Some(UiAction::SplitHorizontal),
                ),
                (
                    "[C]",
                    "Cls",
                    palette.btn_close_bg,
                    Some(UiAction::ClosePane),
                ),
                ("[D]", "Det", palette.btn_detach_bg, Some(UiAction::Detach)),
                ("[T]", "Tab", palette.btn_tab_bg, Some(UiAction::NewTab)),
                ("[Z]", "Zm", palette.btn_tab_bg, None),
                ("[1-9]", "", palette.bar_bg, None),
                ("[Esc]", "", palette.btn_close_bg, None),
            ]
        } else {
            [
                (
                    "[V]",
                    " Split V",
                    palette.btn_split_v_bg,
                    Some(UiAction::SplitVertical),
                ),
                (
                    "[H]",
                    " Split H",
                    palette.btn_split_h_bg,
                    Some(UiAction::SplitHorizontal),
                ),
                (
                    "[C]",
                    " Close",
                    palette.btn_close_bg,
                    Some(UiAction::ClosePane),
                ),
                (
                    "[D]",
                    " Detach",
                    palette.btn_detach_bg,
                    Some(UiAction::Detach),
                ),
                ("[T]", " Tab", palette.btn_tab_bg, Some(UiAction::NewTab)),
                ("[Z]", " Zoom", palette.btn_tab_bg, None),
                ("[1-9]", " Tab", palette.btn_tab_bg, None),
                ("[Esc/Enter]", " Exit", palette.btn_close_bg, None),
            ]
        };

        for (badge, text, badge_bg, action) in cmd_items {
            if x >= left_limit {
                break;
            }
            let start_x = x;
            let b_w = write_str(
                buf,
                x,
                area.y,
                left_limit,
                badge,
                Style::default()
                    .bg(badge_bg)
                    .fg(palette.btn_fg)
                    .add_modifier(Modifier::BOLD),
            );
            x = x.saturating_add(b_w);

            let t_w = write_str(
                buf,
                x,
                area.y,
                left_limit,
                text,
                Style::default().bg(palette.bar_bg).fg(palette.fg),
            );
            x = x.saturating_add(t_w);

            let total_w = x.saturating_sub(start_x);
            if let Some(action) = action {
                if total_w > 0 {
                    cache.push(HitRegion::StatusBtn {
                        action,
                        rect: Rect::new(start_x, area.y, total_w, 1),
                    });
                }
            }

            x = x.saturating_add(if compact { 1 } else { 2 });
        }
    } else {
        let prefix_badge = if compact { "[C-B]" } else { "[Ctrl+B] Cmd" };
        let p_w = write_str(
            buf,
            x,
            area.y,
            left_limit,
            prefix_badge,
            Style::default()
                .bg(palette.btn_detach_bg)
                .fg(palette.btn_fg)
                .add_modifier(Modifier::BOLD),
        );
        x = x
            .saturating_add(p_w)
            .saturating_add(if compact { 1 } else { 2 });

        let items: [(&str, &str, Color, UiAction); 5] = if compact {
            [
                (
                    "[V]",
                    "SplitV",
                    palette.btn_split_v_bg,
                    UiAction::SplitVertical,
                ),
                (
                    "[H]",
                    "SplitH",
                    palette.btn_split_h_bg,
                    UiAction::SplitHorizontal,
                ),
                ("[C]", "Close", palette.btn_close_bg, UiAction::ClosePane),
                ("[D]", "Det", palette.btn_detach_bg, UiAction::Detach),
                ("[T]", "+Tab", palette.btn_tab_bg, UiAction::NewTab),
            ]
        } else {
            [
                (
                    "[V]",
                    " Split V",
                    palette.btn_split_v_bg,
                    UiAction::SplitVertical,
                ),
                (
                    "[H]",
                    " Split H",
                    palette.btn_split_h_bg,
                    UiAction::SplitHorizontal,
                ),
                ("[C]", " Close", palette.btn_close_bg, UiAction::ClosePane),
                ("[D]", " Detach", palette.btn_detach_bg, UiAction::Detach),
                ("[T]", " + Tab", palette.btn_tab_bg, UiAction::NewTab),
            ]
        };

        for (badge, text, badge_bg, action) in items {
            if x >= left_limit {
                break;
            }
            let start_x = x;
            let b_w = write_str(
                buf,
                x,
                area.y,
                left_limit,
                badge,
                Style::default()
                    .bg(badge_bg)
                    .fg(palette.btn_fg)
                    .add_modifier(Modifier::BOLD),
            );
            x = x.saturating_add(b_w);

            let t_w = write_str(
                buf,
                x,
                area.y,
                left_limit,
                text,
                Style::default().bg(palette.bar_bg).fg(palette.fg),
            );
            x = x.saturating_add(t_w);

            let total_w = x.saturating_sub(start_x);
            if total_w > 0 {
                cache.push(HitRegion::StatusBtn {
                    action,
                    rect: Rect::new(start_x, area.y, total_w, 1),
                });
            }

            // Spacing between buttons.
            x = x.saturating_add(if compact { 1 } else { 2 });
        }
    }

    // Draw right-aligned Mouse toggle button.
    let mouse_bg = if mouse_enabled {
        palette.mouse_on_bg
    } else {
        palette.mouse_off_bg
    };
    let w = write_str(
        buf,
        mouse_x,
        area.y,
        right_edge,
        mouse_label,
        Style::default()
            .bg(mouse_bg)
            .fg(palette.btn_fg)
            .add_modifier(Modifier::BOLD),
    );
    if w > 0 {
        cache.push(HitRegion::StatusBtn {
            action: UiAction::ToggleMouse,
            rect: Rect::new(mouse_x, area.y, w, 1),
        });
    }
}

fn write_str(
    buf: &mut Buffer,
    start_x: u16,
    y: u16,
    right_limit: u16,
    text: &str,
    style: Style,
) -> u16 {
    let mut x = start_x;
    for ch in text.chars() {
        if x >= right_limit {
            break;
        }
        buf[(x, y)].set_char(ch).set_style(style);
        x = x.saturating_add(1);
    }
    x.saturating_sub(start_x)
}

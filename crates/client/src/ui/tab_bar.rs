//! Top tab bar (`TAB_BAR_HEIGHT = 1`) showing session badge, tabs, `[+]`, and clock.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rmux_protocol::TabSummary;

use crate::theme::Theme;
use crate::ui::layout_cache::{HitRegion, LayoutCache};

/// Renders the top tab bar and records its interactive [`HitRegion`]s.
pub fn render_tab_bar(
    area: Rect,
    buf: &mut Buffer,
    session_name: &str,
    tabs: &[TabSummary],
    clock_text: Option<&str>,
    theme: &Theme,
    cache: &mut LayoutCache,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let palette = &theme.palette;
    let icons = &theme.icons;
    let base_style = Style::default().bg(palette.bar_bg).fg(palette.fg);

    // Fill background.
    for x in area.x..area.x.saturating_add(area.width) {
        buf[(x, area.y)].set_char(' ').set_style(base_style);
    }

    let right_edge = area.x.saturating_add(area.width);
    let mut x = area.x;

    // 1. Session badge: ` ● work `
    let badge_text = if icons.session_dot.is_empty() {
        format!(" {session_name} ")
    } else {
        format!(" {} {session_name} ", icons.session_dot)
    };
    let badge_max = area.width.min(20);
    let badge_rendered = truncate_str(&badge_text, badge_max as usize);
    let badge_w = write_str(
        buf,
        x,
        area.y,
        right_edge,
        &badge_rendered,
        Style::default()
            .bg(palette.session_badge_bg)
            .fg(palette.session_badge_fg)
            .add_modifier(Modifier::BOLD),
    );
    if badge_w > 0 {
        cache.push(HitRegion::SessionBadge {
            rect: Rect::new(x, area.y, badge_w, 1),
        });
        x = x.saturating_add(badge_w);
    }

    // Reserve clock area on the far right if there is enough room.
    let clock_str = clock_text.map(|c| {
        if icons.clock.is_empty() {
            format!(" {c} ")
        } else {
            format!(" {} {c} ", icons.clock)
        }
    });
    let mut tab_right_limit = right_edge;
    if let Some(ref clk) = clock_str {
        let clk_w = clk.chars().count() as u16;
        // Hide clock first if the bar is extremely narrow.
        if area.width >= clk_w.saturating_add(badge_w).saturating_add(24) {
            let clk_x = right_edge.saturating_sub(clk_w);
            write_str(
                buf,
                clk_x,
                area.y,
                right_edge,
                clk,
                Style::default().bg(palette.bar_bg).fg(palette.fg_muted),
            );
            tab_right_limit = clk_x;
        }
    }

    // Small gap after session badge.
    if x < tab_right_limit {
        x = x.saturating_add(1);
    }

    // Reserve space for the `[+]` button.
    let new_btn_label = "[+]";
    let new_btn_w = new_btn_label.len() as u16;
    let available_for_tabs = tab_right_limit
        .saturating_sub(x)
        .saturating_sub(new_btn_w.saturating_add(1));

    // 2. Tabs with horizontal windowing keeping the active tab always visible.
    if !tabs.is_empty() && available_for_tabs > 0 {
        let labels: Vec<String> = tabs
            .iter()
            .map(|t| {
                let display_idx = t.index + 1;
                let star = if t.active { "*" } else { "" };
                let zoom = if t.zoomed { "Z" } else { "" };
                if t.name.is_empty() {
                    format!(" {display_idx}{star}{zoom} ")
                } else {
                    format!(" {display_idx}:{}{star}{zoom} ", t.name)
                }
            })
            .collect();
        let active_pos = tabs.iter().position(|t| t.active).unwrap_or(0);
        let (start, end, has_left, has_right) =
            compute_visible_tab_window(&labels, active_pos, available_for_tabs as usize);

        if has_left && x < tab_right_limit {
            let w = write_str(
                buf,
                x,
                area.y,
                tab_right_limit,
                icons.tab_overflow_left,
                Style::default().bg(palette.bar_bg).fg(palette.fg_muted),
            );
            x = x.saturating_add(w);
        }

        let max_tabs_end = if has_right {
            tab_right_limit.saturating_sub(new_btn_w.saturating_add(2))
        } else {
            tab_right_limit.saturating_sub(new_btn_w.saturating_add(1))
        };

        for (i, label) in labels.iter().enumerate().take(end).skip(start) {
            if x >= max_tabs_end {
                break;
            }
            let remaining = max_tabs_end.saturating_sub(x) as usize;
            let text = truncate_str(label, remaining);
            let style = if tabs[i].active {
                Style::default()
                    .bg(palette.tab_active_bg)
                    .fg(palette.tab_active_fg)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .bg(palette.bar_bg)
                    .fg(palette.tab_inactive_fg)
            };
            let w = write_str(buf, x, area.y, max_tabs_end, &text, style);
            if w > 0 {
                cache.push(HitRegion::Tab {
                    index: tabs[i].index,
                    rect: Rect::new(x, area.y, w, 1),
                });
                x = x.saturating_add(w);
            }
        }

        if has_right && x < tab_right_limit.saturating_sub(new_btn_w.saturating_add(1)) {
            let w = write_str(
                buf,
                x,
                area.y,
                tab_right_limit,
                icons.tab_overflow_right,
                Style::default().bg(palette.bar_bg).fg(palette.fg_muted),
            );
            x = x.saturating_add(w);
        }
    }

    // 3. New tab button `[+]`
    if x < tab_right_limit {
        x = x.saturating_add(1);
    }
    if x.saturating_add(new_btn_w) <= tab_right_limit {
        let w = write_str(
            buf,
            x,
            area.y,
            tab_right_limit,
            new_btn_label,
            Style::default()
                .bg(palette.new_tab_bg)
                .fg(palette.new_tab_fg)
                .add_modifier(Modifier::BOLD),
        );
        if w > 0 {
            cache.push(HitRegion::NewTabBtn {
                rect: Rect::new(x, area.y, w, 1),
            });
        }
    }
}

/// Computes a contiguous slice `[start..end)` of tabs containing `active_pos`
/// that fits within `budget` columns, plus whether left/right overflow markers are needed.
fn compute_visible_tab_window(
    labels: &[String],
    active_pos: usize,
    budget: usize,
) -> (usize, usize, bool, bool) {
    let total_width: usize = labels.iter().map(|s| s.chars().count()).sum();
    if total_width <= budget {
        return (0, labels.len(), false, false);
    }

    // Reserve up to 2 columns for potential `<` and `>` indicators.
    let inner_budget = budget.saturating_sub(2).max(1);
    let mut start = active_pos;
    let mut end = active_pos + 1;
    let mut used = labels[active_pos].chars().count();

    if used >= inner_budget {
        return (start, end, start > 0, end < labels.len());
    }

    loop {
        let mut progressed = false;
        if end < labels.len() {
            let next_w = labels[end].chars().count();
            if used + next_w <= inner_budget {
                used += next_w;
                end += 1;
                progressed = true;
            }
        }
        if start > 0 {
            let prev_w = labels[start - 1].chars().count();
            if used + prev_w <= inner_budget {
                used += prev_w;
                start -= 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }

    (start, end, start > 0, end < labels.len())
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('~');
    out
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

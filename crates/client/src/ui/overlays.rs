//! Overlay popups: transient toast, session picker, rename window, and close confirmation.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rmux_protocol::{PaneId, SessionSummary, ToastLevel};

use crate::app_state::{OverlayState, ToastState};
use crate::theme::Theme;

/// Renders the active modal overlay (if any) and transient toast notification.
pub fn render_overlays(
    area: Rect,
    buf: &mut Buffer,
    overlay: &OverlayState,
    toast: Option<&ToastState>,
    theme: &Theme,
) {
    if area.width < 10 || area.height < 4 {
        return;
    }

    match overlay {
        OverlayState::None => {}
        OverlayState::SessionPicker { sessions, selected } => {
            render_session_picker(area, buf, sessions, *selected, theme);
        }
        OverlayState::RenameWindow { index, input } => {
            render_rename_dialog(area, buf, *index, input, theme);
        }
        OverlayState::ConfirmClosePane { pane_id } => {
            render_confirm_close_dialog(area, buf, *pane_id, theme);
        }
    }

    if let Some(t) = toast {
        render_toast(area, buf, t, theme);
    }
}

/// Renders a compact toast notification in the bottom-right corner above the status bar
/// so it never obscures clickable status bar buttons.
fn render_toast(area: Rect, buf: &mut Buffer, toast: &ToastState, theme: &Theme) {
    let palette = &theme.palette;
    let bg = match toast.level {
        ToastLevel::Info => palette.toast_info_bg,
        ToastLevel::Warning => palette.toast_warn_bg,
        ToastLevel::Error => palette.toast_error_bg,
    };
    let style = Style::default()
        .bg(bg)
        .fg(palette.toast_fg)
        .add_modifier(Modifier::BOLD);

    let max_w = area.width.saturating_sub(2).min(48) as usize;
    let text = truncate_str(&format!(" {} ", toast.message), max_w);
    let w = text.chars().count() as u16;
    if w == 0 {
        return;
    }

    let x = area.x.saturating_add(area.width).saturating_sub(w + 1);
    // Position 1 row above the bottom status bar.
    let y = area.y.saturating_add(area.height).saturating_sub(2);
    write_str(buf, x, y, area.x.saturating_add(area.width), &text, style);
}

fn render_session_picker(
    area: Rect,
    buf: &mut Buffer,
    sessions: &[SessionSummary],
    selected: usize,
    theme: &Theme,
) {
    let w = area.width.saturating_sub(4).clamp(24, 52);
    let rows = sessions.len().max(1) as u16;
    let h = (rows + 3).min(area.height.saturating_sub(2)).max(4);
    let popup = centered_rect(area, w, h);
    draw_box(buf, popup, " Switch Session ", theme);

    let inner_x = popup.x + 1;
    let inner_right = popup.x.saturating_add(popup.width.saturating_sub(1));

    if sessions.is_empty() {
        write_str(
            buf,
            inner_x,
            popup.y + 1,
            inner_right,
            "(no sessions)",
            Style::default()
                .fg(theme.palette.fg_muted)
                .bg(theme.palette.overlay_bg),
        );
        return;
    }

    for (idx, sess) in sessions.iter().enumerate() {
        let y = popup.y + 1 + idx as u16;
        if y >= popup.y.saturating_add(popup.height.saturating_sub(1)) {
            break;
        }
        let line = format!(
            " {} ({}w, {}p, {}c) ",
            sess.name, sess.window_count, sess.pane_count, sess.attached_clients
        );
        let style = if idx == selected {
            Style::default()
                .bg(theme.palette.tab_active_bg)
                .fg(theme.palette.tab_active_fg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .bg(theme.palette.overlay_bg)
                .fg(theme.palette.fg)
        };
        for cx in inner_x..inner_right {
            buf[(cx, y)].set_char(' ').set_style(style);
        }
        write_str(buf, inner_x, y, inner_right, &line, style);
    }
}

fn render_rename_dialog(area: Rect, buf: &mut Buffer, index: usize, input: &str, theme: &Theme) {
    let w = area.width.saturating_sub(4).clamp(24, 46);
    let h = 4.min(area.height.saturating_sub(2));
    let popup = centered_rect(area, w, h);
    let title = format!(" Rename Window {} ", index + 1);
    draw_box(buf, popup, &title, theme);

    let inner_x = popup.x + 1;
    let inner_right = popup.x.saturating_add(popup.width.saturating_sub(1));
    if popup.height >= 3 {
        write_str(
            buf,
            inner_x,
            popup.y + 1,
            inner_right,
            &format!("> {input}_"),
            Style::default()
                .bg(theme.palette.overlay_bg)
                .fg(theme.palette.fg),
        );
    }
    if popup.height >= 4 {
        write_str(
            buf,
            inner_x,
            popup.y + 2,
            inner_right,
            "Enter: save  Esc: cancel",
            Style::default()
                .bg(theme.palette.overlay_bg)
                .fg(theme.palette.fg_muted),
        );
    }
}

fn render_confirm_close_dialog(area: Rect, buf: &mut Buffer, pane_id: PaneId, theme: &Theme) {
    let w = area.width.saturating_sub(4).clamp(28, 48);
    let h = 4.min(area.height.saturating_sub(2));
    let popup = centered_rect(area, w, h);
    draw_box(buf, popup, " Close Busy Pane? ", theme);

    let inner_x = popup.x + 1;
    let inner_right = popup.x.saturating_add(popup.width.saturating_sub(1));
    if popup.height >= 3 {
        write_str(
            buf,
            inner_x,
            popup.y + 1,
            inner_right,
            &format!("Pane {} is running a process.", pane_id.0),
            Style::default()
                .bg(theme.palette.overlay_bg)
                .fg(theme.palette.fg),
        );
    }
    if popup.height >= 4 {
        write_str(
            buf,
            inner_x,
            popup.y + 2,
            inner_right,
            "[Y] Close   [N/Esc] Cancel",
            Style::default()
                .bg(theme.palette.overlay_bg)
                .fg(theme.palette.toast_warn_bg),
        );
    }
}

fn draw_box(buf: &mut Buffer, rect: Rect, title: &str, theme: &Theme) {
    let palette = &theme.palette;
    let icons = &theme.icons;
    let bg_style = Style::default().bg(palette.overlay_bg).fg(palette.fg);
    let border_style = Style::default()
        .bg(palette.overlay_bg)
        .fg(palette.overlay_border);

    let right = rect.x.saturating_add(rect.width.saturating_sub(1));
    let bottom = rect.y.saturating_add(rect.height.saturating_sub(1));

    for y in rect.y..=bottom {
        for x in rect.x..=right {
            buf[(x, y)].set_char(' ').set_style(bg_style);
        }
    }
    for x in rect.x..=right {
        buf[(x, rect.y)]
            .set_char(icons.border_h)
            .set_style(border_style);
        buf[(x, bottom)]
            .set_char(icons.border_h)
            .set_style(border_style);
    }
    for y in rect.y..=bottom {
        buf[(rect.x, y)]
            .set_char(icons.border_v)
            .set_style(border_style);
        buf[(right, y)]
            .set_char(icons.border_v)
            .set_style(border_style);
    }
    buf[(rect.x, rect.y)]
        .set_char(icons.border_tl)
        .set_style(border_style);
    buf[(right, rect.y)]
        .set_char(icons.border_tr)
        .set_style(border_style);
    buf[(rect.x, bottom)]
        .set_char(icons.border_bl)
        .set_style(border_style);
    buf[(right, bottom)]
        .set_char(icons.border_br)
        .set_style(border_style);

    let t = truncate_str(title, rect.width.saturating_sub(2) as usize);
    let tx = rect.x + (rect.width.saturating_sub(t.chars().count() as u16)) / 2;
    write_str(
        buf,
        tx,
        rect.y,
        right,
        &t,
        Style::default()
            .bg(palette.overlay_bg)
            .fg(palette.overlay_border)
            .add_modifier(Modifier::BOLD),
    );
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let x = area.x + area.width.saturating_sub(width) / 2;
    let y = area.y + area.height.saturating_sub(height) / 2;
    Rect::new(x, y, width.min(area.width), height.min(area.height))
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

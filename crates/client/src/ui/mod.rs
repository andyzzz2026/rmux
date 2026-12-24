//! `ratatui` UI components and top-level frame renderer for `rmux-client`.

pub mod layout_cache;
pub mod overlays;
pub mod pane_view;
pub mod status_bar;
pub mod tab_bar;

use ratatui::layout::Rect;
use ratatui::Frame;
use rmux_protocol::{STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT};

use crate::app_state::ClientViewState;
use crate::theme::Theme;
use crate::ui::layout_cache::LayoutCache;

/// Renders the full `rmux` UI into `frame` and updates `cache` with interactive hit regions.
pub fn render_app(
    frame: &mut Frame<'_>,
    state: &ClientViewState,
    theme: &Theme,
    cache: &mut LayoutCache,
) {
    cache.clear();
    let area = frame.area();
    let buf = frame.buffer_mut();

    if area.width == 0 || area.height == 0 {
        return;
    }

    let tab_h = TAB_BAR_HEIGHT.min(area.height);
    let status_h = if area.height > tab_h {
        STATUS_BAR_HEIGHT.min(area.height.saturating_sub(tab_h))
    } else {
        0
    };
    let workspace_h = area.height.saturating_sub(tab_h).saturating_sub(status_h);

    let tab_area = Rect::new(area.x, area.y, area.width, tab_h);
    let workspace_area = Rect::new(
        area.x,
        area.y.saturating_add(tab_h),
        area.width,
        workspace_h,
    );
    let status_area = Rect::new(
        area.x,
        area.y.saturating_add(tab_h).saturating_add(workspace_h),
        area.width,
        status_h,
    );

    tab_bar::render_tab_bar(
        tab_area,
        buf,
        &state.session_name,
        &state.tabs,
        state.clock_text.as_deref(),
        theme,
        cache,
    );

    let cursor_pos = pane_view::render_panes(
        workspace_area,
        buf,
        &state.panes,
        &state.borders,
        &state.pane_frames,
        theme,
        cache,
    );

    if status_h > 0 {
        status_bar::render_status_bar(
            status_area,
            buf,
            state.mouse_enabled,
            state.command_mode,
            theme,
            cache,
        );
    }

    overlays::render_overlays(area, buf, &state.overlay, state.toast.as_ref(), theme);

    // Only place the real terminal cursor when no modal overlay is active.
    if matches!(state.overlay, crate::app_state::OverlayState::None) {
        if let Some((cx, cy)) = cursor_pos {
            frame.set_cursor_position((cx, cy));
        }
    }
}

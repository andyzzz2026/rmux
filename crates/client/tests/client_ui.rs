use std::path::Path;
use std::time::Instant;

use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;
use ratatui::Terminal;
use rmux_client::app_state::{ClientViewState, OverlayState, PaneRenderState};
use rmux_client::connection::{build_daemon_command, kill_session, list_sessions};
use rmux_client::theme::{ResolvedIconMode, ResolvedThemeMode, Theme};
use rmux_client::ui::layout_cache::{HitRegion, LayoutCache, UiAction};
use rmux_client::ui::pane_view::scrollbar_thumb_row;
use rmux_client::ui::render_app;
use rmux_protocol::{
    BorderId, BorderInfo, CellColor, PaneId, PaneLayoutInfo, PaneModeFlags, Rect, SplitDir,
    StyledLine, StyledSpan, TabSummary, ToastLevel, WindowId,
};

fn row_text(buf: &Buffer, y: u16) -> String {
    (0..buf.area.width)
        .map(|x| buf[(x, y)].symbol())
        .collect::<Vec<_>>()
        .join("")
}

fn mock_mockup_state(width: u16, height: u16) -> ClientViewState {
    let mut state = ClientViewState::new("work", true);
    state.clock_text = Some("10:20".to_string());
    state.tabs = vec![
        TabSummary {
            id: WindowId(1),
            index: 0,
            name: "server".to_string(),
            active: true,
            pane_count: 3,
            zoomed: false,
        },
        TabSummary {
            id: WindowId(2),
            index: 1,
            name: "database".to_string(),
            active: false,
            pane_count: 1,
            zoomed: false,
        },
        TabSummary {
            id: WindowId(3),
            index: 2,
            name: "git".to_string(),
            active: false,
            pane_count: 1,
            zoomed: false,
        },
        TabSummary {
            id: WindowId(4),
            index: 3,
            name: "docs".to_string(),
            active: false,
            pane_count: 1,
            zoomed: false,
        },
    ];

    let work_h = height.saturating_sub(2);
    let left_w = width / 2;
    let right_w = width.saturating_sub(left_w);
    let top_h = work_h / 2;
    let bot_h = work_h.saturating_sub(top_h);

    state.panes = vec![
        PaneLayoutInfo {
            pane_id: PaneId(1),
            display_index: 1,
            outer_rect: Rect {
                x: 0,
                y: 1,
                width: left_w,
                height: work_h,
            },
            inner_rect: Rect {
                x: 1,
                y: 2,
                width: left_w.saturating_sub(2),
                height: work_h.saturating_sub(2),
            },
            title: "shell".to_string(),
            focused: true,
            scroll_offset: 0,
            scrollback_len: 0,
            modes: PaneModeFlags::default(),
            is_busy: false,
            zoomed: false,
        },
        PaneLayoutInfo {
            pane_id: PaneId(2),
            display_index: 2,
            outer_rect: Rect {
                x: left_w,
                y: 1,
                width: right_w,
                height: top_h,
            },
            inner_rect: Rect {
                x: left_w + 1,
                y: 2,
                width: right_w.saturating_sub(2),
                height: top_h.saturating_sub(2),
            },
            title: "logs".to_string(),
            focused: false,
            scroll_offset: 12,
            scrollback_len: 100,
            modes: PaneModeFlags::default(),
            is_busy: true,
            zoomed: false,
        },
        PaneLayoutInfo {
            pane_id: PaneId(3),
            display_index: 3,
            outer_rect: Rect {
                x: left_w,
                y: 1 + top_h,
                width: right_w,
                height: bot_h,
            },
            inner_rect: Rect {
                x: left_w + 1,
                y: 2 + top_h,
                width: right_w.saturating_sub(2),
                height: bot_h.saturating_sub(2),
            },
            title: "git".to_string(),
            focused: false,
            scroll_offset: 0,
            scrollback_len: 0,
            modes: PaneModeFlags::default(),
            is_busy: false,
            zoomed: false,
        },
    ];

    state.borders = vec![
        BorderInfo {
            id: BorderId(1),
            direction: SplitDir::Vertical,
            rect: Rect {
                x: left_w.saturating_sub(1),
                y: 1,
                width: 2,
                height: work_h,
            },
            parent_rect: Rect {
                x: 0,
                y: 1,
                width,
                height: work_h,
            },
        },
        BorderInfo {
            id: BorderId(2),
            direction: SplitDir::Horizontal,
            rect: Rect {
                x: left_w,
                y: top_h,
                width: right_w,
                height: 2,
            },
            parent_rect: Rect {
                x: left_w,
                y: 1,
                width: right_w,
                height: work_h,
            },
        },
    ];

    state.pane_frames.insert(
        PaneId(1),
        PaneRenderState {
            lines: vec![
                StyledLine {
                    spans: vec![StyledSpan {
                        text: "$ cargo build --release".to_string(),
                        fg: CellColor::Rgb(0xc0, 0xca, 0xf5),
                        ..StyledSpan::default()
                    }],
                },
                StyledLine {
                    spans: vec![StyledSpan {
                        text: "Finished release target(s)".to_string(),
                        fg: CellColor::Rgb(0x9e, 0xce, 0x6a),
                        bold: true,
                        ..StyledSpan::default()
                    }],
                },
            ],
            cursor: Some((2, 2)),
            scroll_offset: 0,
            scrollback_len: 0,
            modes: PaneModeFlags::default(),
            title: Some("shell".to_string()),
        },
    );

    state.pane_frames.insert(
        PaneId(2),
        PaneRenderState {
            lines: vec![StyledLine {
                spans: vec![StyledSpan {
                    text: "[INFO] Listening on 0.0.0.0:8080".to_string(),
                    fg: CellColor::Indexed(39),
                    ..StyledSpan::default()
                }],
            }],
            cursor: None,
            scroll_offset: 12,
            scrollback_len: 100,
            modes: PaneModeFlags::default(),
            title: Some("logs".to_string()),
        },
    );

    state
}

#[test]
fn render_120x35_mockup_matches_layout_scrollbar_and_hit_regions() {
    let backend = TestBackend::new(120, 35);
    let mut terminal = Terminal::new(backend).unwrap();
    let state = mock_mockup_state(120, 35);
    let theme = Theme::from_resolved(ResolvedThemeMode::TrueColor, ResolvedIconMode::Unicode);
    let mut cache = LayoutCache::new();

    terminal
        .draw(|f| render_app(f, &state, &theme, &mut cache))
        .unwrap();

    let buf = terminal.backend().buffer();
    let top_row = row_text(buf, 0);
    let bottom_row = row_text(buf, 34);

    assert!(top_row.contains("work"));
    assert!(top_row.contains("1:server*"));
    assert!(top_row.contains("2:database"));
    assert!(top_row.contains("3:git"));
    assert!(top_row.contains("4:docs"));
    assert!(top_row.contains("[+]"));
    assert!(top_row.contains("10:20"));

    assert!(bottom_row.contains("[Ctrl+B] Cmd"));
    assert!(bottom_row.contains("[V] Split V"));
    assert!(bottom_row.contains("[H] Split H"));
    assert!(bottom_row.contains("[C] Close"));
    assert!(bottom_row.contains("[D] Detach"));
    assert!(bottom_row.contains("[T] + Tab"));
    assert!(bottom_row.contains("Mouse: ON"));

    // Pane 2 top border shows scroll indicator.
    let pane2_top = row_text(buf, 1);
    assert!(pane2_top.contains("Pane 2: logs"));
    assert!(pane2_top.contains("Scroll: -12"));

    // Scrollbar thumb for Pane 2 (scroll_offset=12, scrollback_len=100) must sit ABOVE bottom.
    let pane2 = &state.panes[1];
    let track_len = pane2.inner_rect.height as usize;
    let expected_row = scrollbar_thumb_row(track_len, 12, 100);
    assert!(expected_row < track_len - 1);
    let bar_x = pane2.outer_rect.x + pane2.outer_rect.width - 1;
    let thumb_y = pane2.inner_rect.y + expected_row as u16;
    assert_eq!(buf[(bar_x, thumb_y)].symbol(), theme.icons.scrollbar_thumb);
    let bottom_y = pane2.inner_rect.y + (track_len - 1) as u16;
    assert_eq!(buf[(bar_x, bottom_y)].symbol(), theme.icons.scrollbar_track);

    // Hit regions cover session badge, 4 tabs, [+], 3 panes, 2 borders, and 6 status buttons.
    assert!(cache
        .regions()
        .iter()
        .any(|r| matches!(r, HitRegion::SessionBadge { rect } if rect.y == 0)));
    assert_eq!(
        cache
            .regions()
            .iter()
            .filter(|r| matches!(r, HitRegion::Tab { .. }))
            .count(),
        4
    );
    assert!(cache
        .regions()
        .iter()
        .any(|r| matches!(r, HitRegion::NewTabBtn { rect } if rect.y == 0)));
    assert_eq!(
        cache
            .regions()
            .iter()
            .filter(|r| matches!(r, HitRegion::Pane { .. }))
            .count(),
        3
    );
    assert_eq!(
        cache
            .regions()
            .iter()
            .filter(|r| matches!(r, HitRegion::Border { .. }))
            .count(),
        2
    );
    assert!(cache.regions().iter().any(
        |r| matches!(r, HitRegion::StatusBtn { action: UiAction::Detach, rect } if rect.y == 34)
    ));
    assert!(cache.regions().iter().any(|r| matches!(
        r,
        HitRegion::StatusBtn {
            action: UiAction::ToggleMouse,
            rect
        } if rect.y == 34
    )));
}

#[test]
fn render_80x24_uses_compact_status_bar_and_handles_6_long_tabs() {
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut state = mock_mockup_state(80, 24);
    state.tabs = (0..6)
        .map(|i| TabSummary {
            id: WindowId(i as u32 + 1),
            index: i,
            name: format!("very-long-service-tab-{i}"),
            active: i == 5,
            pane_count: 1,
            zoomed: false,
        })
        .collect();
    state.push_toast(ToastLevel::Info, "Saved", Instant::now());

    let theme = Theme::from_resolved(ResolvedThemeMode::Color256, ResolvedIconMode::Unicode);
    let mut cache = LayoutCache::new();

    terminal
        .draw(|f| render_app(f, &state, &theme, &mut cache))
        .unwrap();

    let buf = terminal.backend().buffer();
    let top_row = row_text(buf, 0);
    let bottom_row = row_text(buf, 23);
    let toast_row = row_text(buf, 22);

    // Active tab (index 5 -> displayed as 6) remains visible and `[+]` stays inside the bar.
    assert!(top_row.contains("6:very-long-service-tab-5*"));
    assert!(top_row.contains("[+]"));

    // Compact status bar keeps `[C-B]`, `[D]Det`, and `M:ON` intact.
    assert!(bottom_row.contains("[C-B]"));
    assert!(bottom_row.contains("[V]SplitV"));
    assert!(bottom_row.contains("[D]Det"));
    assert!(bottom_row.contains("M:ON"));

    // Toast renders above the status bar instead of obscuring buttons.
    assert!(toast_row.contains("Saved"));
}

#[test]
fn render_minimal_ascii_emits_no_rgb_or_nerd_font_glyphs() {
    let backend = TestBackend::new(100, 30);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut state = mock_mockup_state(100, 30);
    state.overlay = OverlayState::ConfirmClosePane { pane_id: PaneId(2) };
    let theme = Theme::from_resolved(ResolvedThemeMode::MinimalAscii, ResolvedIconMode::Ascii);
    let mut cache = LayoutCache::new();

    terminal
        .draw(|f| render_app(f, &state, &theme, &mut cache))
        .unwrap();

    let buf = terminal.backend().buffer();
    for cell in buf.content() {
        assert!(
            !matches!(cell.fg, Color::Rgb(_, _, _)),
            "unexpected RGB fg in MinimalAscii mode: {:?}",
            cell.fg
        );
        assert!(
            !matches!(cell.bg, Color::Rgb(_, _, _)),
            "unexpected RGB bg in MinimalAscii mode: {:?}",
            cell.bg
        );
        assert!(
            !cell.symbol().contains('\u{f017}') && !cell.symbol().contains('\u{f120}'),
            "unexpected Nerd Font glyph in Ascii mode: {:?}",
            cell.symbol()
        );
    }

    let pane2_top = row_text(buf, 1);
    assert!(pane2_top.contains("Scroll: -12"));
    assert!(!pane2_top.contains('▲'));
}

#[test]
fn daemon_command_uses_null_stdio_and_does_not_hang_parent_pipe() {
    let mut cmd = build_daemon_command(
        Path::new("/bin/sh"),
        &["-c", "echo leaked; sleep 0.05"],
        None,
    );
    let mut child = cmd.spawn().unwrap();
    // Because stdout/stderr are Stdio::null(), the child cannot pass pipe handles back.
    assert!(child.stdout.is_none());
    assert!(child.stderr.is_none());
    assert!(child.stdin.is_none());
    let status = child.wait().unwrap();
    assert!(status.success());
}

#[test]
fn render_command_mode_status_bar_shows_inline_menu() {
    let backend = TestBackend::new(120, 35);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut state = mock_mockup_state(120, 35);
    state.command_mode = true;
    let theme = Theme::from_resolved(ResolvedThemeMode::TrueColor, ResolvedIconMode::Unicode);
    let mut cache = LayoutCache::new();

    terminal
        .draw(|f| render_app(f, &state, &theme, &mut cache))
        .unwrap();

    let bottom_row = row_text(terminal.backend().buffer(), 34);
    assert!(bottom_row.contains("COMMAND"));
    assert!(bottom_row.contains("[V] Split V"));
    assert!(bottom_row.contains("[H] Split H"));
    assert!(bottom_row.contains("[C] Close"));
    assert!(bottom_row.contains("[D] Detach"));
    assert!(bottom_row.contains("[T] Tab"));
    assert!(bottom_row.contains("[Z] Zoom"));
    assert!(bottom_row.contains("[Esc/Enter] Exit"));
    assert!(bottom_row.contains("Mouse: ON"));
}

#[test]
fn render_unnamed_tabs_omit_colon_and_use_1_based_index() {
    let backend = TestBackend::new(80, 24);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut state = mock_mockup_state(80, 24);
    state.tabs = vec![
        TabSummary {
            id: WindowId(1),
            index: 0,
            name: String::new(),
            active: true,
            pane_count: 1,
            zoomed: false,
        },
        TabSummary {
            id: WindowId(2),
            index: 1,
            name: String::new(),
            active: false,
            pane_count: 1,
            zoomed: true,
        },
        TabSummary {
            id: WindowId(3),
            index: 2,
            name: "logs".to_string(),
            active: false,
            pane_count: 1,
            zoomed: false,
        },
    ];
    state.overlay = OverlayState::RenameWindow {
        index: 0,
        input: String::new(),
    };

    let theme = Theme::from_resolved(ResolvedThemeMode::TrueColor, ResolvedIconMode::Unicode);
    let mut cache = LayoutCache::new();

    terminal
        .draw(|f| render_app(f, &state, &theme, &mut cache))
        .unwrap();

    let buf = terminal.backend().buffer();
    let top_row = row_text(buf, 0);
    assert!(top_row.contains(" 1* "));
    assert!(!top_row.contains("1:*"));
    assert!(!top_row.contains("0:1*"));
    assert!(top_row.contains(" 2Z "));
    assert!(top_row.contains(" 3:logs "));

    let all_rows: String = (0..24)
        .map(|y| row_text(buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(all_rows.contains("Rename Window 1"));
}

#[tokio::test]
async fn list_and_kill_sessions_do_not_auto_spawn_server() {
    let missing_sock = Path::new("/tmp/rmux-nonexistent-client-test-12345.sock");
    let _ = std::fs::remove_file(missing_sock);

    assert!(list_sessions(Some(missing_sock)).await.is_err());
    assert!(kill_session(Some(missing_sock), "work").await.is_err());
    assert!(!missing_sock.exists());
}

//! Tests for Phase 7: configurable keymap, PTY encoding, mouse hit-testing, and OSC 52.

use std::time::{Duration, Instant};

use crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use rmux_client::app_state::{ClientViewState, PaneRenderState};
use rmux_client::input::{
    compute_border_ratio, encode_key_event, encode_mouse_event, encode_paste, format_osc52,
    write_osc52, DragState, KeyAction, KeyMatch, Keymap, MouseController, MouseOutcome,
};
use rmux_client::ui::layout_cache::{HitRegion, LayoutCache, UiAction};
use rmux_common::KeybindingsConfig;
use rmux_protocol::{
    BorderId, ClientMsg, FocusDir, MouseProtocolEncoding, MouseProtocolMode, PaneId,
    PaneLayoutInfo, PaneModeFlags, Rect as ProtoRect, SplitDir,
};

fn key(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, mods)
}

fn mouse(kind: MouseEventKind, col: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: col,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

#[test]
fn default_keymap_matches_all_phase7_bindings() {
    let mut km = Keymap::from_config(&KeybindingsConfig::default());

    // Bare 'v' and 't' are forwarded to the shell until Command Mode is armed with Ctrl+B.
    assert_eq!(
        km.match_key(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        KeyMatch::Unmatched
    );
    assert!(!km.is_prefix_pending());

    let arm = |km: &mut Keymap| {
        assert_eq!(
            km.match_key(key(KeyCode::Char('b'), KeyModifiers::CONTROL)),
            KeyMatch::ConsumedPrefix
        );
        assert!(km.is_prefix_pending());
    };

    arm(&mut km);
    assert_eq!(
        km.match_key(key(KeyCode::Char('t'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::NewWindow)
    );
    // Sticky Command Mode remains armed across layout, navigation, and tab actions.
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SplitVertical)
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Char('h'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SplitHorizontal)
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Char('c'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::ClosePane)
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Char('m'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::ToggleMouse)
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Char('3'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SwitchWindow(2))
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Left, KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::Focus(FocusDir::Left))
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Right, KeyModifiers::SHIFT)),
        KeyMatch::Action(KeyAction::ResizeBorder {
            dir: FocusDir::Right,
            delta_ratio: 0.05,
        })
    );
    assert!(km.is_prefix_pending());

    assert_eq!(
        km.match_key(key(KeyCode::Up, KeyModifiers::SHIFT)),
        KeyMatch::Action(KeyAction::ResizeBorder {
            dir: FocusDir::Up,
            delta_ratio: -0.05,
        })
    );
    assert!(km.is_prefix_pending());

    // Unmatched keys stay inside Sticky Command Mode and are ignored.
    assert_eq!(
        km.match_key(key(KeyCode::Char('x'), KeyModifiers::NONE)),
        KeyMatch::Ignored
    );
    assert!(km.is_prefix_pending());

    // Detach, RenameWindow, and SessionPicker exit Command Mode automatically.
    assert_eq!(
        km.match_key(key(KeyCode::Char('d'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::Detach)
    );
    assert!(!km.is_prefix_pending());

    arm(&mut km);
    assert_eq!(
        km.match_key(key(KeyCode::Char('r'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::RenameWindow)
    );
    assert!(!km.is_prefix_pending());

    arm(&mut km);
    assert_eq!(
        km.match_key(key(KeyCode::Char('p'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SessionPicker)
    );
    assert!(!km.is_prefix_pending());

    // Direct scroll aliases remain active even without arming Command Mode.
    assert_eq!(
        km.match_key(key(KeyCode::PageUp, KeyModifiers::SHIFT)),
        KeyMatch::Action(KeyAction::ScrollUp)
    );
    assert_eq!(
        km.match_key(key(KeyCode::PageDown, KeyModifiers::ALT)),
        KeyMatch::Action(KeyAction::ScrollDown)
    );

    // Esc and Enter exit Command Mode cleanly.
    arm(&mut km);
    assert_eq!(
        km.match_key(key(KeyCode::Esc, KeyModifiers::NONE)),
        KeyMatch::Ignored
    );
    assert!(!km.is_prefix_pending());

    arm(&mut km);
    assert_eq!(
        km.match_key(key(KeyCode::Enter, KeyModifiers::NONE)),
        KeyMatch::Ignored
    );
    assert!(!km.is_prefix_pending());

    // Key release events must be ignored.
    let rel = KeyEvent::new_with_kind(KeyCode::Char('t'), KeyModifiers::ALT, KeyEventKind::Release);
    assert_eq!(km.match_key(rel), KeyMatch::Ignored);
}

#[test]
fn custom_prefix_keymap_supports_arm_action_and_double_prefix() {
    let cfg = KeybindingsConfig {
        prefix: Some("ctrl+b".to_string()),
        split_vertical: "v".to_string(),
        split_horizontal: "h".to_string(),
        detach: "d".to_string(),
        ..KeybindingsConfig::default()
    };
    let mut km = Keymap::from_config(&cfg);

    // Bare 'v' is forwarded when prefix is not armed.
    assert_eq!(
        km.match_key(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        KeyMatch::Unmatched
    );

    // Arm prefix with Ctrl+B, then 'v' triggers SplitVertical and stays sticky.
    let ctrl_b = key(KeyCode::Char('b'), KeyModifiers::CONTROL);
    assert_eq!(km.match_key(ctrl_b), KeyMatch::ConsumedPrefix);
    assert!(km.is_prefix_pending());
    assert_eq!(
        km.match_key(key(KeyCode::Char('v'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SplitVertical)
    );
    assert!(km.is_prefix_pending());

    // Continue with digit switch without re-pressing Ctrl+B.
    assert_eq!(
        km.match_key(key(KeyCode::Char('2'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::SwitchWindow(1))
    );
    assert!(km.is_prefix_pending());

    // Exit Sticky Command Mode with Esc, then verify double prefix forwards literal Ctrl+B.
    assert_eq!(
        km.match_key(key(KeyCode::Esc, KeyModifiers::NONE)),
        KeyMatch::Ignored
    );
    assert!(!km.is_prefix_pending());
    assert_eq!(km.match_key(ctrl_b), KeyMatch::ConsumedPrefix);
    assert_eq!(km.match_key(ctrl_b), KeyMatch::ForwardLiteral(ctrl_b));
    assert!(!km.is_prefix_pending());
}

#[test]
fn pty_encode_respects_application_cursor_and_bracketed_paste() {
    let normal = PaneModeFlags::default();
    let app = PaneModeFlags {
        application_cursor: true,
        bracketed_paste: true,
        ..PaneModeFlags::default()
    };

    assert_eq!(
        encode_key_event(key(KeyCode::Up, KeyModifiers::NONE), normal),
        Some(b"\x1b[A".to_vec())
    );
    assert_eq!(
        encode_key_event(key(KeyCode::Up, KeyModifiers::NONE), app),
        Some(b"\x1bOA".to_vec())
    );
    assert_eq!(
        encode_key_event(key(KeyCode::Home, KeyModifiers::NONE), normal),
        Some(b"\x1b[H".to_vec())
    );
    assert_eq!(
        encode_key_event(key(KeyCode::End, KeyModifiers::NONE), app),
        Some(b"\x1bOF".to_vec())
    );
    assert_eq!(
        encode_key_event(key(KeyCode::Char('c'), KeyModifiers::CONTROL), normal),
        Some(vec![0x03])
    );
    assert_eq!(
        encode_key_event(key(KeyCode::Char('d'), KeyModifiers::CONTROL), normal),
        Some(vec![0x04])
    );
    assert_eq!(
        encode_key_event(key(KeyCode::Char('ệ'), KeyModifiers::NONE), normal),
        Some("ệ".as_bytes().to_vec())
    );
    assert_eq!(
        encode_key_event(key(KeyCode::F(5), KeyModifiers::NONE), normal),
        Some(b"\x1b[15~".to_vec())
    );

    assert_eq!(encode_paste("hello", normal), b"hello".to_vec());
    assert_eq!(
        encode_paste("hello", app),
        b"\x1b[200~hello\x1b[201~".to_vec()
    );
}

#[test]
fn mouse_clicks_tabs_double_click_session_and_status_buttons() {
    let state = ClientViewState::new("work", true);
    let mut cache = LayoutCache::new();
    cache.push(HitRegion::SessionBadge {
        rect: Rect::new(0, 0, 8, 1),
    });
    cache.push(HitRegion::Tab {
        index: 1,
        rect: Rect::new(10, 0, 12, 1),
    });
    cache.push(HitRegion::NewTabBtn {
        rect: Rect::new(23, 0, 3, 1),
    });
    cache.push(HitRegion::StatusBtn {
        action: UiAction::SplitVertical,
        rect: Rect::new(16, 23, 16, 1),
    });

    let mut mc = MouseController::new();
    let t0 = Instant::now();

    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 2, 0),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::OpenSessionPicker
    );
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 24, 0),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::NewWindow { name: None }])
    );
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 20, 23),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::UiAction(UiAction::SplitVertical)
    );

    // Single click on tab 1 switches window; second click within 400ms opens rename dialog.
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 12, 0),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::SwitchWindow { index: 1 }])
    );
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 12, 0),
            &state,
            &cache,
            t0 + Duration::from_millis(200)
        ),
        MouseOutcome::OpenRenameWindow { index: 1 }
    );
}

#[test]
fn mouse_border_drag_uses_absolute_clamped_ratio() {
    let parent = Rect::new(0, 1, 100, 22);
    let mut cache = LayoutCache::new();
    cache.push(HitRegion::Border {
        id: BorderId(7),
        dir: SplitDir::Vertical,
        rect: Rect::new(49, 1, 2, 22),
        parent_rect: parent,
    });
    let state = ClientViewState::new("work", true);
    let mut mc = MouseController::new();
    let t0 = Instant::now();

    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 50, 10),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::None
    );
    assert!(matches!(
        mc.drag_state(),
        Some(DragState::Border {
            border_id: BorderId(7),
            ..
        })
    ));

    // Drag to column 60 -> 0.60
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Drag(MouseButton::Left), 60, 10),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::SetSplitRatio {
            border_id: BorderId(7),
            ratio: 0.6,
        }])
    );

    // Drag past left bound -> clamped to 0.15
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Drag(MouseButton::Left), 2, 10),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::SetSplitRatio {
            border_id: BorderId(7),
            ratio: 0.15,
        }])
    );

    // Drag past right bound -> clamped to 0.85
    assert_eq!(
        compute_border_ratio(SplitDir::Vertical, parent, 99, 10),
        0.85
    );

    mc.handle_mouse(
        mouse(MouseEventKind::Up(MouseButton::Left), 99, 10),
        &state,
        &cache,
        t0,
    );
    assert_eq!(mc.drag_state(), None);
}

#[test]
fn mouse_app_sgr_drag_stays_pinned_and_scroll_targets_unfocused_pane() {
    let mut state = ClientViewState::new("work", true);
    let modes_sgr = PaneModeFlags {
        is_alt_screen: true,
        mouse_mode: MouseProtocolMode::ButtonMotion,
        mouse_encoding: MouseProtocolEncoding::Sgr,
        ..PaneModeFlags::default()
    };
    state.panes = vec![
        PaneLayoutInfo {
            pane_id: PaneId(1),
            display_index: 1,
            outer_rect: ProtoRect {
                x: 0,
                y: 1,
                width: 40,
                height: 20,
            },
            inner_rect: ProtoRect {
                x: 1,
                y: 2,
                width: 38,
                height: 18,
            },
            title: "htop".to_string(),
            focused: true,
            scroll_offset: 0,
            scrollback_len: 0,
            modes: modes_sgr,
            is_busy: true,
            zoomed: false,
        },
        PaneLayoutInfo {
            pane_id: PaneId(2),
            display_index: 2,
            outer_rect: ProtoRect {
                x: 40,
                y: 1,
                width: 40,
                height: 20,
            },
            inner_rect: ProtoRect {
                x: 41,
                y: 2,
                width: 38,
                height: 18,
            },
            title: "logs".to_string(),
            focused: false,
            scroll_offset: 5,
            scrollback_len: 100,
            modes: PaneModeFlags::default(),
            is_busy: false,
            zoomed: false,
        },
    ];
    state.pane_frames.insert(
        PaneId(1),
        PaneRenderState {
            modes: modes_sgr,
            ..PaneRenderState::default()
        },
    );

    let mut cache = LayoutCache::new();
    cache.push(HitRegion::Pane {
        id: PaneId(1),
        outer_rect: Rect::new(0, 1, 40, 20),
        inner_rect: Rect::new(1, 2, 38, 18),
    });
    cache.push(HitRegion::Pane {
        id: PaneId(2),
        outer_rect: Rect::new(40, 1, 40, 20),
        inner_rect: Rect::new(41, 2, 38, 18),
    });

    let mut mc = MouseController::new();
    let t0 = Instant::now();

    // Down at (5, 4) inside pane 1 -> rel (5, 3) 1-based.
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Down(MouseButton::Left), 5, 4),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::Input {
            pane_id: Some(PaneId(1)),
            bytes: encode_mouse_event(0, 5, 3, false, MouseProtocolEncoding::Sgr),
        }])
    );

    // Drag outside pane 1 onto (60, 10) -> still pinned to pane 1 and clamped to (38, 9).
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Drag(MouseButton::Left), 60, 10),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::Input {
            pane_id: Some(PaneId(1)),
            bytes: b"\x1b[<32;38;9M".to_vec(),
        }])
    );

    // Up releases on pane 1.
    assert_eq!(
        mc.handle_mouse(
            mouse(MouseEventKind::Up(MouseButton::Left), 60, 10),
            &state,
            &cache,
            t0
        ),
        MouseOutcome::Send(vec![ClientMsg::Input {
            pane_id: Some(PaneId(1)),
            bytes: b"\x1b[<0;38;9m".to_vec(),
        }])
    );
    assert_eq!(mc.drag_state(), None);

    // Wheel scroll on unfocused pane 2 sends rel_col/rel_row (0-based).
    assert_eq!(
        mc.handle_mouse(mouse(MouseEventKind::ScrollUp, 45, 7), &state, &cache, t0),
        MouseOutcome::Send(vec![ClientMsg::Scroll {
            pane_id: Some(PaneId(2)),
            delta: -3,
            rel_col: Some(4),
            rel_row: Some(5),
        }])
    );
}

#[test]
fn osc52_forwards_base64_verbatim_without_double_encoding() {
    let payload = "aGVsbG8="; // base64("hello")
    assert_eq!(format_osc52(payload), "\x1b]52;c;aGVsbG8=\x07");

    let mut out = Vec::new();
    write_osc52(&mut out, payload).unwrap();
    assert_eq!(out, b"\x1b]52;c;aGVsbG8=\x07");
}

#[test]
fn zoom_pane_keybinding_matches_default_and_prefix_mode() {
    let mut prefixed = Keymap::from_config(&KeybindingsConfig::default());
    assert_eq!(
        prefixed.match_key(key(KeyCode::Char('b'), KeyModifiers::CONTROL)),
        KeyMatch::ConsumedPrefix
    );
    assert_eq!(
        prefixed.match_key(key(KeyCode::Char('z'), KeyModifiers::NONE)),
        KeyMatch::Action(KeyAction::ToggleZoom)
    );

    let cfg = KeybindingsConfig {
        prefix: None,
        zoom_pane: "alt+z".to_string(),
        ..KeybindingsConfig::default()
    };
    let mut direct = Keymap::from_config(&cfg);
    assert_eq!(
        direct.match_key(key(KeyCode::Char('z'), KeyModifiers::ALT)),
        KeyMatch::Action(KeyAction::ToggleZoom)
    );
}

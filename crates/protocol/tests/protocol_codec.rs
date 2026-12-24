use rmux_protocol::{
    read_msg, write_msg, BorderId, BorderInfo, CellAttrs, CellColor, ClientId, ClientMsg,
    CodecError, FocusDir, MouseProtocolEncoding, MouseProtocolMode, PaneId, PaneLayoutInfo,
    PaneModeFlags, Rect, ServerMsg, SessionId, SessionSummary, SplitDir, StyledLine, StyledSpan,
    TabSummary, ToastLevel, WindowId, MAX_FRAME_SIZE, MIN_PANE_OUTER_HEIGHT, MIN_PANE_OUTER_WIDTH,
    PROTOCOL_VERSION, STATUS_BAR_HEIGHT, TAB_BAR_HEIGHT,
};
use tokio::io::{duplex, AsyncWriteExt};

fn sample_modes() -> PaneModeFlags {
    PaneModeFlags {
        is_alt_screen: true,
        mouse_mode: MouseProtocolMode::ButtonMotion,
        mouse_encoding: MouseProtocolEncoding::Sgr,
        application_cursor: true,
        bracketed_paste: true,
    }
}

fn all_client_messages() -> Vec<ClientMsg> {
    vec![
        ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("work".to_string()),
            create_if_missing: true,
            cols: 120,
            rows: 36,
        },
        ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: None,
            create_if_missing: false,
            cols: 80,
            rows: 24,
        },
        ClientMsg::ListSessions,
        ClientMsg::Input {
            pane_id: Some(PaneId(7)),
            bytes: b"ls -la\n".to_vec(),
        },
        ClientMsg::Input {
            pane_id: None,
            bytes: vec![0x1b, b'[', b'A'],
        },
        ClientMsg::Resize {
            cols: 100,
            rows: 40,
        },
        ClientMsg::Scroll {
            pane_id: Some(PaneId(3)),
            delta: -3,
            rel_col: Some(12),
            rel_row: Some(5),
        },
        ClientMsg::ScrollToOffset {
            pane_id: PaneId(3),
            offset: 250,
        },
        ClientMsg::SplitPane {
            pane_id: Some(PaneId(1)),
            direction: SplitDir::Vertical,
        },
        ClientMsg::SplitPane {
            pane_id: None,
            direction: SplitDir::Horizontal,
        },
        ClientMsg::ClosePane {
            pane_id: Some(PaneId(2)),
            force: false,
        },
        ClientMsg::FocusDirection {
            dir: FocusDir::Left,
        },
        ClientMsg::FocusPane { pane_id: PaneId(4) },
        ClientMsg::SetSplitRatio {
            border_id: BorderId(9),
            ratio: 0.42,
        },
        ClientMsg::ResizeActiveBorder {
            dir: FocusDir::Right,
            delta_ratio: 0.05,
        },
        ClientMsg::NewWindow {
            name: Some("logs".to_string()),
        },
        ClientMsg::NewWindow { name: None },
        ClientMsg::SwitchWindow { index: 2 },
        ClientMsg::SwitchSession {
            name: "backend".to_string(),
        },
        ClientMsg::RenameWindow {
            index: 1,
            name: "database".to_string(),
        },
        ClientMsg::CloseWindow { index: 3 },
        ClientMsg::Detach,
        ClientMsg::KillSession {
            name: "temp".to_string(),
        },
    ]
}

fn all_server_messages() -> Vec<ServerMsg> {
    let span = StyledSpan {
        text: "hello".to_string(),
        fg: CellColor::Rgb(120, 200, 255),
        bg: CellColor::Indexed(16),
        bold: true,
        italic: false,
        underline: true,
        inverse: false,
    };
    assert_eq!(
        span.attrs(),
        CellAttrs {
            bold: true,
            italic: false,
            underline: true,
            inverse: false,
        }
    );

    vec![
        ServerMsg::HelloAck {
            protocol_version: PROTOCOL_VERSION,
            session_id: SessionId(1),
            session_name: "work".to_string(),
            client_id: ClientId(42),
        },
        ServerMsg::SessionList {
            sessions: vec![SessionSummary {
                id: SessionId(1),
                name: "work".to_string(),
                window_count: 3,
                pane_count: 5,
                attached_clients: 2,
            }],
        },
        ServerMsg::SessionKilled {
            name: "temp".to_string(),
            existed: true,
        },
        ServerMsg::LayoutUpdate {
            session_name: "work".to_string(),
            tabs: vec![TabSummary {
                id: WindowId(10),
                index: 0,
                name: "server".to_string(),
                active: true,
                pane_count: 2,
                zoomed: false,
            }],
            panes: vec![PaneLayoutInfo {
                pane_id: PaneId(1),
                display_index: 1,
                outer_rect: Rect {
                    x: 0,
                    y: TAB_BAR_HEIGHT,
                    width: 40,
                    height: 22,
                },
                inner_rect: Rect {
                    x: 1,
                    y: TAB_BAR_HEIGHT + 1,
                    width: 38,
                    height: 20,
                },
                title: "bash".to_string(),
                focused: true,
                scroll_offset: 12,
                scrollback_len: 500,
                modes: sample_modes(),
                is_busy: true,
                zoomed: false,
            }],
            borders: vec![BorderInfo {
                id: BorderId(1),
                direction: SplitDir::Vertical,
                rect: Rect {
                    x: 39,
                    y: TAB_BAR_HEIGHT,
                    width: 2,
                    height: 22,
                },
                parent_rect: Rect {
                    x: 0,
                    y: TAB_BAR_HEIGHT,
                    width: 80,
                    height: 22,
                },
            }],
        },
        ServerMsg::PaneFrame {
            pane_id: PaneId(1),
            lines: vec![
                StyledLine {
                    spans: vec![
                        span,
                        StyledSpan {
                            text: " world".to_string(),
                            fg: CellColor::Default,
                            bg: CellColor::Default,
                            ..StyledSpan::default()
                        },
                    ],
                },
                StyledLine::default(),
            ],
            cursor: Some((5, 0)),
            scroll_offset: 0,
            scrollback_len: 100,
            modes: PaneModeFlags {
                mouse_mode: MouseProtocolMode::PressRelease,
                mouse_encoding: MouseProtocolEncoding::Utf8,
                ..PaneModeFlags::default()
            },
            title: Some("vim main.rs".to_string()),
        },
        ServerMsg::ClipboardCopy {
            data_base64: "aGVsbG8=".to_string(),
        },
        ServerMsg::ConfirmClosePane { pane_id: PaneId(3) },
        ServerMsg::Toast {
            level: ToastLevel::Warning,
            message: "Pane is busy".to_string(),
        },
        ServerMsg::Detached {
            reason: Some("user requested".to_string()),
        },
        ServerMsg::Error {
            message: "session not found".to_string(),
        },
    ]
}

#[test]
fn layout_constants_match_contract() {
    assert_eq!(TAB_BAR_HEIGHT, 1);
    assert_eq!(STATUS_BAR_HEIGHT, 1);
    assert_eq!(MIN_PANE_OUTER_WIDTH, 4);
    assert_eq!(MIN_PANE_OUTER_HEIGHT, 3);
    assert_eq!(PROTOCOL_VERSION, 2);
}

#[tokio::test]
async fn round_trip_all_client_messages() {
    let (mut writer, mut reader) = duplex(64 * 1024);
    let messages = all_client_messages();

    let send_msgs = messages.clone();
    let writer_task = tokio::spawn(async move {
        for msg in &send_msgs {
            write_msg(&mut writer, msg).await.unwrap();
        }
        writer.shutdown().await.unwrap();
    });

    let mut received = Vec::new();
    while let Some(msg) = read_msg::<_, ClientMsg>(&mut reader).await.unwrap() {
        received.push(msg);
    }

    writer_task.await.unwrap();
    assert_eq!(received, messages);
}

#[tokio::test]
async fn round_trip_all_server_messages() {
    let (mut writer, mut reader) = duplex(64 * 1024);
    let messages = all_server_messages();

    let send_msgs = messages.clone();
    let writer_task = tokio::spawn(async move {
        for msg in &send_msgs {
            write_msg(&mut writer, msg).await.unwrap();
        }
        writer.shutdown().await.unwrap();
    });

    let mut received = Vec::new();
    while let Some(msg) = read_msg::<_, ServerMsg>(&mut reader).await.unwrap() {
        received.push(msg);
    }

    writer_task.await.unwrap();
    assert_eq!(received, messages);
}

#[tokio::test]
async fn read_clean_eof_returns_none() {
    let (mut writer, mut reader) = duplex(16);
    writer.shutdown().await.unwrap();
    let res = read_msg::<_, ClientMsg>(&mut reader).await.unwrap();
    assert_eq!(res, None);
}

#[tokio::test]
async fn read_truncated_header_returns_unexpected_eof() {
    let (mut writer, mut reader) = duplex(16);
    writer.write_all(&[0x00, 0x05]).await.unwrap();
    writer.shutdown().await.unwrap();

    let err = read_msg::<_, ClientMsg>(&mut reader).await.unwrap_err();
    assert!(matches!(err, CodecError::UnexpectedEof));
}

#[tokio::test]
async fn read_truncated_payload_returns_unexpected_eof() {
    let (mut writer, mut reader) = duplex(16);
    writer.write_all(&10u32.to_be_bytes()).await.unwrap();
    writer.write_all(&[1, 2, 3, 4]).await.unwrap();
    writer.shutdown().await.unwrap();

    let err = read_msg::<_, ClientMsg>(&mut reader).await.unwrap_err();
    assert!(matches!(err, CodecError::UnexpectedEof));
}

#[tokio::test]
async fn write_oversized_frame_is_rejected_before_sending() {
    let (mut writer, _reader) = duplex(64);
    let msg = ClientMsg::Input {
        pane_id: None,
        bytes: vec![0u8; MAX_FRAME_SIZE + 1],
    };

    let err = write_msg(&mut writer, &msg).await.unwrap_err();
    assert!(matches!(err, CodecError::FrameTooLarge { .. }));
}

#[tokio::test]
async fn read_oversized_frame_header_is_rejected() {
    let (mut writer, mut reader) = duplex(64);
    let oversized_len = (MAX_FRAME_SIZE as u32) + 1;
    writer
        .write_all(&oversized_len.to_be_bytes())
        .await
        .unwrap();
    writer.shutdown().await.unwrap();

    let err = read_msg::<_, ClientMsg>(&mut reader).await.unwrap_err();
    assert!(matches!(
        err,
        CodecError::FrameTooLarge { size, max } if size == MAX_FRAME_SIZE + 1 && max == MAX_FRAME_SIZE
    ));
}

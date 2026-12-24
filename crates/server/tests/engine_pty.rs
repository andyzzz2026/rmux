use std::time::Duration;

use rmux_common::AppConfig;
use rmux_protocol::{
    CellColor, MouseProtocolEncoding, MouseProtocolMode, PaneId, ServerMsg, StyledLine,
};
use rmux_server::engine::{
    extract_frame_from_screen, extract_pane_frame, Osc52Scanner, PaneEvent, PtyPane,
    PtySpawnOptions, MAX_OSC52_PAYLOAD_BYTES,
};
use tokio::sync::mpsc;

fn frame_lines_text(msg: &ServerMsg) -> Vec<String> {
    match msg {
        ServerMsg::PaneFrame { lines, .. } => lines
            .iter()
            .map(|line: &StyledLine| {
                line.spans
                    .iter()
                    .map(|s| s.text.as_str())
                    .collect::<String>()
            })
            .collect(),
        other => panic!("expected ServerMsg::PaneFrame, got {other:?}"),
    }
}

fn default_test_config() -> AppConfig {
    AppConfig {
        scrollback_lines: 500,
        alt_screen_scroll_fallback: true,
        ..AppConfig::default()
    }
}

#[tokio::test]
async fn pty_seq_200_smart_scroll_and_freeze_on_new_output() {
    let config = default_test_config();
    let (tx, mut rx) = mpsc::channel(256);
    let mut opts = PtySpawnOptions::new(PaneId(1), 80, 24);
    opts.shell = Some("/bin/sh".to_string());
    opts.args = vec!["-c".to_string(), "seq 1 200".to_string()];

    let mut pane = PtyPane::spawn(opts, &config, tx).expect("spawn PtyPane");

    // Drain output until the child exits (with timeout to prevent hanging).
    let drain_result = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(ev) = rx.recv().await {
            match ev {
                PaneEvent::Output(_, bytes) => {
                    pane.feed_output(&bytes);
                }
                PaneEvent::Exited(_, _) => break,
                PaneEvent::ClipboardCopy(_, _) => {}
            }
        }
    })
    .await;
    assert!(drain_result.is_ok(), "timed out waiting for seq 1 200");

    // At scroll_offset == 0, frame must contain line "200".
    let bottom_frame = extract_pane_frame(&mut pane);
    let bottom_text = frame_lines_text(&bottom_frame);
    assert!(
        bottom_text.iter().any(|l| l.trim() == "200"),
        "expected '200' at bottom of frame, got: {bottom_text:?}"
    );
    assert_eq!(pane.scroll_offset(), 0);
    assert!(pane.scrollback_len() > 100);

    // Scroll up 50 lines: offset > 0 and older lines become visible.
    pane.scroll(-50, None, None).expect("scroll up");
    assert_eq!(pane.scroll_offset(), 50);

    let scrolled_before = frame_lines_text(&extract_pane_frame(&mut pane));
    assert!(
        !scrolled_before.iter().any(|l| l.trim() == "200"),
        "did not expect '200' after scrolling up 50 lines"
    );

    // Feed new output while scrolled up -> viewport lines must remain frozen!
    let offset_before_new = pane.scroll_offset();
    pane.feed_output(b"new1\r\nnew2\r\nnew3\r\n");
    assert!(
        pane.scroll_offset() >= offset_before_new + 3,
        "expected scroll_offset to compensate for new lines: before={offset_before_new}, after={}",
        pane.scroll_offset()
    );
    let scrolled_after = frame_lines_text(&extract_pane_frame(&mut pane));
    assert_eq!(
        scrolled_before, scrolled_after,
        "visible scrollback viewport drifted when new output arrived"
    );

    // Typing input on normal screen automatically resets scroll_offset to 0.
    // Ignore WriterClosed because the short-lived child process has already exited.
    let _ = pane.write_input(b"a");
    assert_eq!(pane.scroll_offset(), 0);

    pane.shutdown().await;
}

#[tokio::test]
async fn alternate_screen_without_mouse_never_sends_sgr_sequences() {
    let config = default_test_config();
    let (tx, mut rx) = mpsc::channel(256);
    let mut opts = PtySpawnOptions::new(PaneId(2), 40, 12);
    opts.shell = Some("/bin/sh".to_string());
    // Put terminal in raw mode and print bytes read from stdin in hex/text.
    opts.args = vec![
        "-c".to_string(),
        "stty raw -echo; dd bs=1 count=3 2>/dev/null | od -An -tx1; stty sane".to_string(),
    ];

    let mut pane = PtyPane::spawn(opts, &config, tx).expect("spawn PtyPane");

    // Enter alternate screen WITHOUT enabling mouse tracking.
    pane.feed_output(b"\x1b[?1049h");
    assert!(pane.mode_flags().is_alt_screen);
    assert_eq!(pane.mode_flags().mouse_mode, MouseProtocolMode::None);

    // Give shell a moment to switch tty into raw mode.
    tokio::time::sleep(Duration::from_millis(120)).await;

    // Scroll up once: with alt_screen_scroll_fallback=true, should send "\x1b[A" (3 bytes),
    // NOT "\x1b[<64;...M".
    pane.scroll(-1, Some(5), Some(5)).expect("alt scroll");

    let mut output = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(ev) = rx.recv().await {
            match ev {
                PaneEvent::Output(_, bytes) => output.extend_from_slice(&bytes),
                PaneEvent::Exited(_, _) => break,
                PaneEvent::ClipboardCopy(_, _) => {}
            }
        }
    })
    .await;

    let out_str = String::from_utf8_lossy(&output);
    // "\x1b[A" is hex "1b 5b 41".
    assert!(
        out_str.contains("1b") && out_str.contains("5b") && out_str.contains("41"),
        "expected ESC [ A (1b 5b 41), got: {out_str:?}"
    );
    assert!(
        !out_str.contains("3c"),
        "unexpected '<' (0x3c) SGR mouse sequence byte in: {out_str:?}"
    );

    pane.shutdown().await;
}

#[tokio::test]
async fn shutdown_sleep_60_exits_cleanly_without_zombie() {
    let config = default_test_config();
    let (tx, mut rx) = mpsc::channel(64);
    let mut opts = PtySpawnOptions::new(PaneId(3), 80, 24);
    opts.shell = Some("/bin/sh".to_string());
    opts.args = vec!["-c".to_string(), "sleep 60".to_string()];

    let mut pane = PtyPane::spawn(opts, &config, tx).expect("spawn sleep 60");
    let pid = pane.child_pid().expect("child pid present");

    let exit_code = tokio::time::timeout(Duration::from_secs(3), pane.shutdown())
        .await
        .expect("shutdown timed out");
    assert!(exit_code.is_some(), "expected child to be reaped cleanly");

    // Reader task must emit Exited and terminate.
    let mut saw_exit = false;
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(ev) = rx.recv().await {
            if matches!(ev, PaneEvent::Exited(PaneId(3), _)) {
                saw_exit = true;
                break;
            }
        }
    })
    .await;
    assert!(saw_exit, "reader task did not emit Exited event");

    // Verify no zombie remains in /proc/<pid>/stat.
    let stat_path = format!("/proc/{pid}/stat");
    if let Ok(stat) = std::fs::read_to_string(stat_path) {
        assert!(
            !stat.contains(") Z "),
            "process {pid} is still a zombie: {stat}"
        );
    }
}

#[test]
fn screen_convert_coalesces_styled_spans_correctly() {
    let mut parser = vt100::Parser::new(4, 30, 0);
    // Red "RED", green bold "GRN", truecolor RGB "RGB", reset "END"
    parser.process(b"\x1b[31mRED\x1b[1;32mGRN\x1b[0;38;2;10;20;30mRGB\x1b[0mEND");

    let frame = extract_frame_from_screen(PaneId(7), parser.screen(), 0, 0, Some("sh".to_string()));
    let ServerMsg::PaneFrame {
        pane_id,
        lines,
        cursor,
        modes,
        title,
        ..
    } = frame
    else {
        panic!("expected PaneFrame");
    };

    assert_eq!(pane_id, PaneId(7));
    assert_eq!(title.as_deref(), Some("sh"));
    assert_eq!(cursor, Some((12, 0)));
    assert_eq!(modes.mouse_mode, MouseProtocolMode::None);
    assert_eq!(modes.mouse_encoding, MouseProtocolEncoding::Default);
    assert_eq!(lines.len(), 4);

    let spans = &lines[0].spans;
    assert_eq!(spans.len(), 4);

    assert_eq!(spans[0].text, "RED");
    assert_eq!(spans[0].fg, CellColor::Indexed(1));
    assert!(!spans[0].bold);

    assert_eq!(spans[1].text, "GRN");
    assert_eq!(spans[1].fg, CellColor::Indexed(2));
    assert!(spans[1].bold);

    assert_eq!(spans[2].text, "RGB");
    assert_eq!(spans[2].fg, CellColor::Rgb(10, 20, 30));
    assert!(!spans[2].bold);

    assert!(spans[3].text.starts_with("END"));
    assert_eq!(spans[3].fg, CellColor::Default);
}

#[test]
fn osc52_scanner_handles_chunk_boundaries_and_validation() {
    let mut scanner = Osc52Scanner::new();

    // Split across chunk boundaries with BEL terminator.
    assert!(scanner.feed(b"hello \x1b]52;c;SGVs").is_empty());
    let found = scanner.feed(b"bG8=\x07 world");
    assert_eq!(found, vec!["SGVsbG8="]);

    // Split with ST terminator (\x1b\\).
    assert!(scanner.feed(b"\x1b]52;p;d29y\x1b").is_empty());
    let found_st = scanner.feed(b"\\");
    assert_eq!(found_st, vec!["d29y"]);

    // Query sequence (`?`) must be ignored.
    assert!(scanner.feed(b"\x1b]52;c;?\x07").is_empty());

    // Invalid base64 byte aborts sequence.
    assert!(scanner.feed(b"\x1b]52;c;abc!def\x07").is_empty());

    // Oversized payload is discarded cleanly.
    assert!(scanner.feed(b"\x1b]52;c;").is_empty());
    let big = vec![b'A'; MAX_OSC52_PAYLOAD_BYTES + 16];
    assert!(scanner.feed(&big).is_empty());
    assert!(scanner.feed(b"\x07").is_empty());
}

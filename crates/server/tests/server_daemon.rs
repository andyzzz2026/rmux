//! Integration tests for `rmux-server` daemon, socket security, and multi-client hub.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rmux_common::AppConfig;
use rmux_protocol::{
    read_msg, write_msg, ClientMsg, ServerMsg, SplitDir, StyledLine, PROTOCOL_VERSION,
};
use rmux_server::run_server;
use tokio::net::UnixStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;

struct TestServer {
    dir: PathBuf,
    sock_path: PathBuf,
    task: JoinHandle<anyhow::Result<()>>,
}

impl TestServer {
    async fn start(label: &str) -> Self {
        let pid = std::process::id();
        let dir = PathBuf::from(format!("/tmp/rmux-test-{pid}-{label}"));
        let _ = fs::remove_dir_all(&dir);
        let sock_path = dir.join("test.sock");

        let config = AppConfig {
            fps: 30,
            default_shell: Some("/bin/sh".to_string()),
            confirm_close_busy_pane: false,
            ..AppConfig::default()
        };

        let sock_clone = sock_path.clone();
        let task = tokio::spawn(async move { run_server(config, Some(sock_clone)).await });

        // Wait until the socket file appears and accepts connections.
        for _ in 0..100 {
            if sock_path.exists() && UnixStream::connect(&sock_path).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(
            sock_path.exists(),
            "server failed to create socket at {}",
            sock_path.display()
        );

        Self {
            dir,
            sock_path,
            task,
        }
    }

    async fn connect(&self) -> UnixStream {
        UnixStream::connect(&self.sock_path)
            .await
            .expect("failed to connect to test server socket")
    }

    fn cleanup(self) {
        self.task.abort();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn frame_text(lines: &[StyledLine]) -> String {
    lines
        .iter()
        .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

async fn recv_msg(stream: &mut UnixStream) -> Option<ServerMsg> {
    timeout(Duration::from_secs(5), read_msg::<_, ServerMsg>(stream))
        .await
        .expect("timed out waiting for server message")
        .expect("codec error while reading server message")
}

async fn recv_until<F>(stream: &mut UnixStream, mut predicate: F) -> ServerMsg
where
    F: FnMut(&ServerMsg) -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out waiting for matching ServerMsg"
        );
        let msg = timeout(remaining, read_msg::<_, ServerMsg>(stream))
            .await
            .expect("timed out waiting for ServerMsg")
            .expect("codec error reading ServerMsg")
            .expect("unexpected EOF before matching ServerMsg");
        if predicate(&msg) {
            return msg;
        }
    }
}

fn check_permissions(dir: &Path, sock: &Path) {
    let dir_mode = fs::symlink_metadata(dir)
        .expect("stat socket dir")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dir_mode, 0o700, "socket directory must be 0700");

    let sock_mode = fs::symlink_metadata(sock)
        .expect("stat socket file")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600, "socket file must be 0600");
}

#[tokio::test]
async fn persist_session_across_detach_and_reattach() {
    let server = TestServer::start("persist").await;
    check_permissions(&server.dir, &server.sock_path);

    // Client A creates session, echoes marker, detaches.
    let mut client_a = server.connect().await;
    write_msg(
        &mut client_a,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("work".to_string()),
            create_if_missing: true,
            cols: 80,
            rows: 24,
        },
    )
    .await
    .unwrap();

    let ack = recv_until(&mut client_a, |m| matches!(m, ServerMsg::HelloAck { .. })).await;
    assert!(matches!(
        ack,
        ServerMsg::HelloAck { session_name, .. } if session_name == "work"
    ));

    write_msg(
        &mut client_a,
        &ClientMsg::Input {
            pane_id: None,
            bytes: b"echo HELLO_PERSIST\n".to_vec(),
        },
    )
    .await
    .unwrap();

    let _ = recv_until(&mut client_a, |m| match m {
        ServerMsg::PaneFrame { lines, .. } => frame_text(lines).contains("HELLO_PERSIST"),
        _ => false,
    })
    .await;

    write_msg(&mut client_a, &ClientMsg::Detach).await.unwrap();
    let _ = recv_until(&mut client_a, |m| matches!(m, ServerMsg::Detached { .. })).await;
    drop(client_a);

    // Client B reattaches with create_if_missing: false and still sees HELLO_PERSIST.
    let mut client_b = server.connect().await;
    write_msg(
        &mut client_b,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("work".to_string()),
            create_if_missing: false,
            cols: 80,
            rows: 24,
        },
    )
    .await
    .unwrap();

    let _ = recv_until(&mut client_b, |m| matches!(m, ServerMsg::HelloAck { .. })).await;
    let frame = recv_until(&mut client_b, |m| match m {
        ServerMsg::PaneFrame { lines, .. } => frame_text(lines).contains("HELLO_PERSIST"),
        _ => false,
    })
    .await;
    assert!(matches!(frame, ServerMsg::PaneFrame { .. }));

    server.cleanup();
}

#[tokio::test]
async fn multi_client_active_size_and_restore_on_detach() {
    let server = TestServer::start("multiclient").await;

    let mut client_b = server.connect().await;
    write_msg(
        &mut client_b,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("shared".to_string()),
            create_if_missing: true,
            cols: 120,
            rows: 40,
        },
    )
    .await
    .unwrap();

    let layout_initial = recv_until(&mut client_b, |m| {
        matches!(m, ServerMsg::LayoutUpdate { .. })
    })
    .await;
    let initial_width = match layout_initial {
        ServerMsg::LayoutUpdate { panes, .. } => panes[0].outer_rect.width,
        _ => unreachable!(),
    };
    assert_eq!(initial_width, 120);

    // Client C attaches with smaller cols=60, rows=20 and becomes active client.
    let mut client_c = server.connect().await;
    write_msg(
        &mut client_c,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("shared".to_string()),
            create_if_missing: false,
            cols: 60,
            rows: 20,
        },
    )
    .await
    .unwrap();

    let switched_to_c = recv_until(&mut client_b, |m| match m {
        ServerMsg::LayoutUpdate { panes, .. } => panes[0].outer_rect.width == 60,
        _ => false,
    })
    .await;
    assert!(matches!(switched_to_c, ServerMsg::LayoutUpdate { .. }));

    // Client B interacts (Input) and reclaims active size -> session grows back to 120 cols.
    write_msg(
        &mut client_b,
        &ClientMsg::Input {
            pane_id: None,
            bytes: Vec::new(),
        },
    )
    .await
    .unwrap();
    let switched_to_b = recv_until(&mut client_b, |m| match m {
        ServerMsg::LayoutUpdate { panes, .. } => panes[0].outer_rect.width == 120,
        _ => false,
    })
    .await;
    assert!(matches!(switched_to_b, ServerMsg::LayoutUpdate { .. }));

    // Client C interacts again -> shrinks to 60, then detaches -> restores to Client B (120).
    write_msg(
        &mut client_c,
        &ClientMsg::Input {
            pane_id: None,
            bytes: Vec::new(),
        },
    )
    .await
    .unwrap();
    let _ = recv_until(&mut client_b, |m| match m {
        ServerMsg::LayoutUpdate { panes, .. } => panes[0].outer_rect.width == 60,
        _ => false,
    })
    .await;

    write_msg(&mut client_c, &ClientMsg::Detach).await.unwrap();
    let _ = recv_until(&mut client_c, |m| matches!(m, ServerMsg::Detached { .. })).await;
    drop(client_c);

    let restored = recv_until(&mut client_b, |m| match m {
        ServerMsg::LayoutUpdate { panes, .. } => panes[0].outer_rect.width == 120,
        _ => false,
    })
    .await;
    assert!(matches!(restored, ServerMsg::LayoutUpdate { .. }));

    server.cleanup();
}

#[tokio::test]
async fn split_new_window_switch_list_and_kill_session() {
    let server = TestServer::start("commands").await;
    let mut client = server.connect().await;

    write_msg(
        &mut client,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("alpha".to_string()),
            create_if_missing: true,
            cols: 100,
            rows: 30,
        },
    )
    .await
    .unwrap();
    let _ = recv_until(&mut client, |m| matches!(m, ServerMsg::LayoutUpdate { .. })).await;

    // Split pane horizontally.
    write_msg(
        &mut client,
        &ClientMsg::SplitPane {
            pane_id: None,
            direction: SplitDir::Horizontal,
        },
    )
    .await
    .unwrap();
    let split_layout = recv_until(&mut client, |m| match m {
        ServerMsg::LayoutUpdate { panes, .. } => panes.len() == 2,
        _ => false,
    })
    .await;
    assert!(matches!(split_layout, ServerMsg::LayoutUpdate { .. }));

    // New window.
    write_msg(
        &mut client,
        &ClientMsg::NewWindow {
            name: Some("logs".to_string()),
        },
    )
    .await
    .unwrap();
    let win_layout = recv_until(&mut client, |m| match m {
        ServerMsg::LayoutUpdate { tabs, .. } => tabs.len() == 2,
        _ => false,
    })
    .await;
    assert!(matches!(win_layout, ServerMsg::LayoutUpdate { .. }));

    // SwitchSession to a new session "beta".
    write_msg(
        &mut client,
        &ClientMsg::SwitchSession {
            name: "beta".to_string(),
        },
    )
    .await
    .unwrap();
    let switch_ack = recv_until(&mut client, |m| match m {
        ServerMsg::HelloAck { session_name, .. } => session_name == "beta",
        _ => false,
    })
    .await;
    assert!(matches!(switch_ack, ServerMsg::HelloAck { .. }));

    // ListSessions returns both "alpha" and "beta".
    write_msg(&mut client, &ClientMsg::ListSessions)
        .await
        .unwrap();
    let list = recv_until(&mut client, |m| matches!(m, ServerMsg::SessionList { .. })).await;
    match list {
        ServerMsg::SessionList { sessions } => {
            let names: Vec<&str> = sessions.iter().map(|s| s.name.as_str()).collect();
            assert!(names.contains(&"alpha"), "expected alpha in {names:?}");
            assert!(names.contains(&"beta"), "expected beta in {names:?}");
        }
        _ => unreachable!(),
    }

    // KillSession on "alpha" from an unattached helper client.
    let mut killer = server.connect().await;
    write_msg(
        &mut killer,
        &ClientMsg::KillSession {
            name: "alpha".to_string(),
        },
    )
    .await
    .unwrap();
    let killed = recv_until(&mut killer, |m| {
        matches!(m, ServerMsg::SessionKilled { .. })
    })
    .await;
    assert!(matches!(
        killed,
        ServerMsg::SessionKilled { name, existed: true } if name == "alpha"
    ));

    // Killing again returns existed: false.
    write_msg(
        &mut killer,
        &ClientMsg::KillSession {
            name: "alpha".to_string(),
        },
    )
    .await
    .unwrap();
    let killed_again = recv_until(&mut killer, |m| {
        matches!(m, ServerMsg::SessionKilled { .. })
    })
    .await;
    assert!(matches!(
        killed_again,
        ServerMsg::SessionKilled { name, existed: false } if name == "alpha"
    ));

    server.cleanup();
}

#[tokio::test]
async fn protocol_version_mismatch_returns_error_and_closes() {
    let server = TestServer::start("mismatch").await;
    let mut client = server.connect().await;

    write_msg(
        &mut client,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION + 99,
            session_name: Some("default".to_string()),
            create_if_missing: true,
            cols: 80,
            rows: 24,
        },
    )
    .await
    .unwrap();

    let err_msg = recv_msg(&mut client).await.expect("expected Error message");
    assert!(
        matches!(err_msg, ServerMsg::Error { message } if message.contains("mismatch")),
        "expected mismatch error"
    );

    // Server must close cleanly right after sending the error.
    let eof = recv_msg(&mut client).await;
    assert!(eof.is_none(), "expected clean EOF after protocol mismatch");

    server.cleanup();
}

#[tokio::test]
async fn concurrent_spam_output_and_client_messages_stay_framed() {
    let server = TestServer::start("spam").await;
    let mut client = server.connect().await;

    write_msg(
        &mut client,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("spam".to_string()),
            create_if_missing: true,
            cols: 80,
            rows: 24,
        },
    )
    .await
    .unwrap();
    let _ = recv_until(&mut client, |m| matches!(m, ServerMsg::HelloAck { .. })).await;

    // Trigger heavy output in the PTY.
    write_msg(
        &mut client,
        &ClientMsg::Input {
            pane_id: None,
            bytes: b"seq 1 500; echo SPAM_DONE\n".to_vec(),
        },
    )
    .await
    .unwrap();

    // Immediately fire multiple control messages back-to-back while output is streaming.
    for _ in 0..10 {
        write_msg(&mut client, &ClientMsg::ListSessions)
            .await
            .unwrap();
    }

    let mut list_count = 0usize;
    let mut saw_done = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while list_count < 10 || !saw_done {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(
            !remaining.is_zero(),
            "timed out: list_count={list_count}, saw_done={saw_done}"
        );
        let msg = timeout(remaining, read_msg::<_, ServerMsg>(&mut client))
            .await
            .expect("timed out")
            .expect("framing corrupted during concurrent spam")
            .expect("unexpected EOF");
        match msg {
            ServerMsg::SessionList { .. } => list_count += 1,
            ServerMsg::PaneFrame { lines, .. } if frame_text(&lines).contains("SPAM_DONE") => {
                saw_done = true;
            }
            _ => {}
        }
    }

    assert_eq!(list_count, 10);
    assert!(saw_done);

    server.cleanup();
}

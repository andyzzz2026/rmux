//! End-to-end tests against the single `rmux` CLI binary.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rmux_common::AppConfig;
use rmux_protocol::codec::{read_msg, write_msg};
use rmux_protocol::{ClientMsg, ServerMsg, PROTOCOL_VERSION};
use tokio::net::UnixStream;

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rmux-cli-e2e-{}-{}-{}",
            std::process::id(),
            id,
            label
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn rmux_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_rmux"))
}

struct ServerChild(Child);

impl Drop for ServerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn wait_for_socket(sock: &Path, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if sock.exists() && UnixStream::connect(sock).await.is_ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting for server socket {}", sock.display());
}

async fn create_and_detach_session(sock: &Path, name: &str) {
    let mut stream = UnixStream::connect(sock).await.unwrap();
    write_msg(
        &mut stream,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some(name.to_string()),
            create_if_missing: true,
            cols: 80,
            rows: 24,
        },
    )
    .await
    .unwrap();

    let ack = read_msg::<_, ServerMsg>(&mut stream)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(ack, ServerMsg::HelloAck { session_name, .. } if session_name == name));

    write_msg(&mut stream, &ClientMsg::Detach).await.unwrap();
    // Wait briefly until Detached arrives.
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        match tokio::time::timeout(
            Duration::from_millis(200),
            read_msg::<_, ServerMsg>(&mut stream),
        )
        .await
        {
            Ok(Ok(Some(ServerMsg::Detached { .. }))) | Ok(Ok(None)) => return,
            Ok(Ok(Some(_))) => continue,
            _ => break,
        }
    }
}

#[test]
fn ls_and_kill_without_server_do_not_auto_spawn() {
    let dir = TempDir::new("no-spawn");
    let sock = dir.path.join("rmux.sock");

    let ls_out = Command::new(rmux_bin())
        .args(["ls", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(ls_out.status.success());
    let stdout = String::from_utf8_lossy(&ls_out.stdout);
    assert!(
        stdout.contains("No active sessions"),
        "unexpected stdout: {stdout}"
    );
    assert!(
        !sock.exists(),
        "rmux ls must not create socket or spawn server"
    );

    let kill_out = Command::new(rmux_bin())
        .args(["kill", "foo", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(
        !kill_out.status.success(),
        "rmux kill without server should fail"
    );
    assert!(
        !sock.exists(),
        "rmux kill must not create socket or spawn server"
    );
}

#[test]
fn init_config_writes_valid_default_toml_and_respects_force() {
    let dir = TempDir::new("init-cfg");
    let cfg_path = dir.path.join("sub").join("config.toml");

    let out = Command::new(rmux_bin())
        .args(["init-config", "--path"])
        .arg(&cfg_path)
        .output()
        .unwrap();
    assert!(out.status.success(), "init-config failed: {:?}", out);
    assert!(cfg_path.exists());

    let parsed = AppConfig::load_from_path(&cfg_path).unwrap();
    assert_eq!(parsed, AppConfig::default());

    // Without --force, must refuse to overwrite.
    let out_again = Command::new(rmux_bin())
        .args(["init-config", "--path"])
        .arg(&cfg_path)
        .output()
        .unwrap();
    assert!(!out_again.status.success());

    // With --force, succeeds.
    let out_force = Command::new(rmux_bin())
        .args(["init-config", "--force", "--path"])
        .arg(&cfg_path)
        .output()
        .unwrap();
    assert!(out_force.status.success());
}

#[tokio::test]
async fn server_lifecycle_create_two_sessions_ls_kill_and_auto_exit() {
    let dir = TempDir::new("lifecycle");
    let sock = dir.path.join("rmux.sock");

    let mut server = ServerChild(
        Command::new(rmux_bin())
            .args(["server", "--socket"])
            .arg(&sock)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    wait_for_socket(&sock, Duration::from_secs(3)).await;

    create_and_detach_session(&sock, "backend").await;
    create_and_detach_session(&sock, "frontend").await;

    let ls_both = Command::new(rmux_bin())
        .args(["ls", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(ls_both.status.success());
    let text = String::from_utf8_lossy(&ls_both.stdout);
    assert!(text.contains("backend"), "missing backend in: {text}");
    assert!(text.contains("frontend"), "missing frontend in: {text}");

    let kill_fe = Command::new(rmux_bin())
        .args(["kill", "frontend", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(kill_fe.status.success());

    let ls_one = Command::new(rmux_bin())
        .args(["ls", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(ls_one.status.success());
    let text = String::from_utf8_lossy(&ls_one.stdout);
    assert!(text.contains("backend"), "missing backend in: {text}");
    assert!(
        !text.contains("frontend"),
        "frontend should be gone: {text}"
    );

    let kill_be = Command::new(rmux_bin())
        .args(["kill", "backend", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(kill_be.status.success());

    // Server should exit cleanly and remove the socket file.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = server.0.try_wait().unwrap() {
            assert!(
                status.success(),
                "server exited with non-zero status: {status}"
            );
            break;
        }
        if Instant::now() >= deadline {
            panic!("server did not auto-exit after last session was killed");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        !sock.exists(),
        "socket file should be removed after server exit"
    );
}

#[tokio::test]
async fn stress_100k_lines_stays_bounded_and_responsive() {
    let dir = TempDir::new("stress");
    let sock = dir.path.join("rmux.sock");

    let mut server = ServerChild(
        Command::new(rmux_bin())
            .args(["server", "--socket"])
            .arg(&sock)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    wait_for_socket(&sock, Duration::from_secs(3)).await;

    let mut stream = UnixStream::connect(&sock).await.unwrap();
    write_msg(
        &mut stream,
        &ClientMsg::Hello {
            protocol_version: PROTOCOL_VERSION,
            session_name: Some("stress".to_string()),
            create_if_missing: true,
            cols: 120,
            rows: 35,
        },
    )
    .await
    .unwrap();

    // Wait for HelloAck and initial LayoutUpdate.
    let mut pane_id = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && pane_id.is_none() {
        if let Some(ServerMsg::LayoutUpdate { panes, .. }) =
            read_msg::<_, ServerMsg>(&mut stream).await.unwrap()
        {
            pane_id = panes.first().map(|p| p.pane_id);
        }
    }
    let pane_id = pane_id.expect("expected initial pane_id");

    // Flood 100,000 lines into the pane.
    write_msg(
        &mut stream,
        &ClientMsg::Input {
            pane_id: Some(pane_id),
            bytes: b"seq 1 100000; echo DONE''_STRESS\r".to_vec(),
        },
    )
    .await
    .unwrap();

    let default_cap = AppConfig::default().scrollback_lines;
    let mut max_scrollback_seen = 0usize;
    let mut saw_done = false;
    let stress_deadline = Instant::now() + Duration::from_secs(15);

    while Instant::now() < stress_deadline && !saw_done {
        match tokio::time::timeout(
            Duration::from_secs(1),
            read_msg::<_, ServerMsg>(&mut stream),
        )
        .await
        {
            Ok(Ok(Some(ServerMsg::PaneFrame {
                lines,
                scrollback_len,
                ..
            }))) => {
                max_scrollback_seen = max_scrollback_seen.max(scrollback_len);
                assert!(
                    scrollback_len <= default_cap,
                    "scrollback_len {scrollback_len} exceeded cap {default_cap}"
                );
                if lines.iter().any(|l| {
                    let text: String = l.spans.iter().map(|s| s.text.as_str()).collect();
                    text.contains("DONE_STRESS")
                }) {
                    saw_done = true;
                }
            }
            Ok(Ok(Some(_))) => {}
            Ok(Ok(None)) => panic!("server closed socket unexpectedly during stress test"),
            Ok(Err(e)) => panic!("protocol decode error during stress test: {e}"),
            Err(_) => {}
        }
    }

    assert!(
        saw_done,
        "did not observe DONE_STRESS marker in pane frames"
    );
    assert!(
        max_scrollback_seen > 0 && max_scrollback_seen <= default_cap,
        "unexpected max_scrollback_seen: {max_scrollback_seen}"
    );

    // Drop the client connection so the server has no remaining clients or sessions.
    drop(stream);

    // Confirm server responds to KillSession immediately after the flood.
    let kill_out = Command::new(rmux_bin())
        .args(["kill", "stress", "--socket"])
        .arg(&sock)
        .output()
        .unwrap();
    assert!(kill_out.status.success());

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(status) = server.0.try_wait().unwrap() {
            assert!(status.success());
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("server did not exit after killing stress session");
}

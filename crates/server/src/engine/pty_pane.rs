//! PTY process lifecycle, VT100 emulation, smart scrollback, and OSC 52 scanning.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use rmux_common::AppConfig;
use rmux_protocol::{PaneId, PaneModeFlags};
use thiserror::Error;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::engine::screen_convert::map_vt100_modes;

/// Read buffer size for each PTY reader iteration.
const PTY_READ_BUF_SIZE: usize = 8 * 1024;
/// Bounded capacity for outbound PTY output events to the server hub.
const PANE_WRITER_QUEUE_CAP: usize = 256;
/// Maximum allowed base64 payload size for an OSC 52 clipboard sequence (1 MiB).
pub const MAX_OSC52_PAYLOAD_BYTES: usize = 1024 * 1024;
/// Maximum scroll wheel events synthesized in a single `scroll()` call.
const MAX_SCROLL_EVENTS_PER_CALL: usize = 100;

/// Errors returned by the terminal engine.
#[derive(Debug, Error)]
pub enum EngineError {
    #[error("failed to open PTY: {0}")]
    PtyOpen(String),
    #[error("failed to spawn PTY child process: {0}")]
    PtySpawn(String),
    #[error("failed to resize PTY: {0}")]
    PtyResize(String),
    #[error("PTY I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("PTY writer channel is closed")]
    WriterClosed,
    #[error("PTY writer channel is full")]
    WriterFull,
}

/// Internal events emitted by a [`PtyPane`] toward the server hub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneEvent {
    Output(PaneId, Vec<u8>),
    ClipboardCopy(PaneId, String),
    Exited(PaneId, Option<u32>),
}

/// Parameters controlling how a new [`PtyPane`] spawns its child process.
#[derive(Debug, Clone)]
pub struct PtySpawnOptions {
    pub pane_id: PaneId,
    /// Inner pane width (excluding border).
    pub cols: u16,
    /// Inner pane height (excluding border).
    pub rows: u16,
    /// Optional working directory for the child process.
    pub cwd: Option<PathBuf>,
    /// Optional shell binary override; defaults to `config.resolved_shell()`.
    pub shell: Option<String>,
    /// Optional argument list passed after the shell executable (e.g. `["-c", "..."]`).
    pub args: Vec<String>,
}

impl PtySpawnOptions {
    pub fn new(pane_id: PaneId, cols: u16, rows: u16) -> Self {
        Self {
            pane_id,
            cols,
            rows,
            cwd: None,
            shell: None,
            args: Vec::new(),
        }
    }
}

/// Measures the total number of lines currently stored in a `vt100::Parser`'s scrollback buffer.
///
/// In `vt100` 0.15, `screen().scrollback()` returns the current viewport offset (0 = bottom) rather
/// than the total scrollback length. This helper temporarily jumps to `usize::MAX`, reads the
/// clamped offset, and restores the previous offset.
pub fn measure_scrollback_len(parser: &mut vt100::Parser<PaneCallbacks>) -> usize {
    let prev = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(usize::MAX);
    let len = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(prev);
    len
}

/// `vt100` callbacks used by [`PtyPane`] to capture dynamic window titles (OSC 0/2).
#[derive(Debug, Default)]
pub struct PaneCallbacks {
    pub title: Option<String>,
}

impl vt100::Callbacks for PaneCallbacks {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        let parsed = String::from_utf8_lossy(title).into_owned();
        if !parsed.is_empty() {
            self.title = Some(parsed);
        }
    }
}

/// Streaming scanner for OSC 52 clipboard copy sequences (`\x1b]52;<sel>;<base64>(\x07|\x1b\\)`).
///
/// Preserves partial state across arbitrary chunk boundaries (e.g. 8 KB PTY reads) and enforces
/// a strict payload cap ([`MAX_OSC52_PAYLOAD_BYTES`]) and base64 character validation.
#[derive(Debug, Default)]
pub struct Osc52Scanner {
    state: Osc52State,
    payload: Vec<u8>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Osc52State {
    #[default]
    Ground,
    Esc,
    OscStart,
    Match5,
    Match2,
    Selector,
    Payload,
    PayloadEsc,
}

impl Osc52Scanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds a raw byte chunk from the PTY and returns any valid base64 payloads discovered.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        let mut results = Vec::new();
        for &b in bytes {
            match self.state {
                Osc52State::Ground => {
                    if b == 0x1b {
                        self.state = Osc52State::Esc;
                    }
                }
                Osc52State::Esc => {
                    if b == b']' {
                        self.state = Osc52State::OscStart;
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                    } else {
                        self.state = Osc52State::Ground;
                    }
                }
                Osc52State::OscStart => {
                    if b == b'5' {
                        self.state = Osc52State::Match5;
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                    } else {
                        self.state = Osc52State::Ground;
                    }
                }
                Osc52State::Match5 => {
                    if b == b'2' {
                        self.state = Osc52State::Match2;
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                    } else {
                        self.state = Osc52State::Ground;
                    }
                }
                Osc52State::Match2 => {
                    if b == b';' {
                        self.payload.clear();
                        self.state = Osc52State::Selector;
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                    } else {
                        self.state = Osc52State::Ground;
                    }
                }
                Osc52State::Selector => {
                    if b == b';' {
                        self.payload.clear();
                        self.state = Osc52State::Payload;
                    } else if b == 0x07 {
                        self.reset();
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                    } else if !b.is_ascii_alphabetic() {
                        // Unexpected selector byte; abort sequence.
                        self.reset();
                    }
                }
                Osc52State::Payload => {
                    if b == 0x07 {
                        if let Some(encoded) = self.finish_payload() {
                            results.push(encoded);
                        }
                        self.reset();
                    } else if b == 0x1b {
                        self.state = Osc52State::PayloadEsc;
                    } else if b == b'\r' || b == b'\n' {
                        // Ignore line breaks embedded in wrapped base64 streams.
                    } else if is_valid_base64_byte(b) {
                        if self.payload.len() < MAX_OSC52_PAYLOAD_BYTES {
                            self.payload.push(b);
                        } else {
                            // Exceeded max allowed size; discard safely.
                            self.reset();
                        }
                    } else {
                        // Invalid base64 byte (also ignores `?` query requests).
                        self.reset();
                    }
                }
                Osc52State::PayloadEsc => {
                    if b == b'\\' {
                        if let Some(encoded) = self.finish_payload() {
                            results.push(encoded);
                        }
                        self.reset();
                    } else if b == 0x1b {
                        self.state = Osc52State::Esc;
                        self.payload.clear();
                    } else {
                        self.reset();
                    }
                }
            }
        }
        results
    }

    fn finish_payload(&mut self) -> Option<String> {
        if self.payload.is_empty() {
            return None;
        }
        let bytes = std::mem::take(&mut self.payload);
        String::from_utf8(bytes).ok()
    }

    fn reset(&mut self) {
        self.payload.clear();
        self.state = Osc52State::Ground;
    }
}

fn is_valid_base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
}

fn shell_basename(shell: &str) -> String {
    Path::new(shell)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("sh")
        .to_string()
}

/// Manages a single PTY child process, its VT100 screen buffer, smart scrollback, and I/O tasks.
pub struct PtyPane {
    pane_id: PaneId,
    parser: vt100::Parser<PaneCallbacks>,
    scroll_offset: usize,
    scrollback_len: usize,
    max_scrollback: usize,
    dirty: bool,
    title: String,
    alt_screen_scroll_fallback: bool,
    cols: u16,
    rows: u16,
    master: Option<Box<dyn MasterPty + Send>>,
    writer_tx: Option<mpsc::Sender<Vec<u8>>>,
    child: Option<Box<dyn Child + Send + Sync>>,
    child_pid: Option<u32>,
    reader_task: Option<JoinHandle<()>>,
    writer_task: Option<JoinHandle<()>>,
    osc52: Osc52Scanner,
    event_tx: mpsc::Sender<PaneEvent>,
}

impl PtyPane {
    /// Opens a PTY sized to the pane's `inner_rect`, spawns the child shell, and starts
    /// non-blocking reader/writer tasks.
    pub fn spawn(
        options: PtySpawnOptions,
        config: &AppConfig,
        event_tx: mpsc::Sender<PaneEvent>,
    ) -> Result<Self, EngineError> {
        let cols = options.cols.max(1);
        let rows = options.rows.max(1);
        let max_scrollback = config.scrollback_lines;
        let shell = options.shell.unwrap_or_else(|| config.resolved_shell());
        let title = shell_basename(&shell);

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| EngineError::PtyOpen(e.to_string()))?;

        let mut cmd = CommandBuilder::new(&shell);
        for arg in &options.args {
            cmd.arg(arg);
        }

        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("RMUX", "1");
        cmd.env("RMUX_PANE", options.pane_id.0.to_string());

        for var in ["LANG", "LC_ALL"] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }

        if let Some(cwd) = &options.cwd {
            cmd.cwd(cwd);
        } else if let Ok(current_dir) = std::env::current_dir() {
            cmd.cwd(current_dir);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| EngineError::PtySpawn(e.to_string()))?;
        let child_pid = child.process_id();

        // Drop slave immediately in parent so EOF is delivered cleanly when the child exits.
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| EngineError::PtyOpen(e.to_string()))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| EngineError::PtyOpen(e.to_string()))?;

        let pane_id = options.pane_id;
        let reader_tx = event_tx.clone();
        let reader_task = tokio::task::spawn_blocking(move || {
            let mut buf = [0u8; PTY_READ_BUF_SIZE];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if reader_tx
                            .blocking_send(PaneEvent::Output(pane_id, buf[..n].to_vec()))
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) => {
                        // On Linux, reading from a PTY master after the slave closes yields EIO.
                        if e.raw_os_error() != Some(libc::EIO) {
                            tracing::debug!(pane = pane_id.0, error = %e, "PTY reader stopped");
                        }
                        break;
                    }
                }
            }
            let _ = reader_tx.blocking_send(PaneEvent::Exited(pane_id, None));
        });

        let (writer_tx, mut writer_rx) = mpsc::channel::<Vec<u8>>(PANE_WRITER_QUEUE_CAP);
        let writer_task = tokio::task::spawn_blocking(move || {
            while let Some(data) = writer_rx.blocking_recv() {
                if let Err(e) = writer.write_all(&data).and_then(|()| writer.flush()) {
                    if e.raw_os_error() != Some(libc::EIO) {
                        tracing::debug!(pane = pane_id.0, error = %e, "PTY writer stopped");
                    }
                    break;
                }
            }
        });

        let parser =
            vt100::Parser::new_with_callbacks(rows, cols, max_scrollback, PaneCallbacks::default());

        Ok(Self {
            pane_id,
            parser,
            scroll_offset: 0,
            scrollback_len: 0,
            max_scrollback,
            dirty: true,
            title,
            alt_screen_scroll_fallback: config.alt_screen_scroll_fallback,
            cols,
            rows,
            master: Some(pair.master),
            writer_tx: Some(writer_tx),
            child: Some(child),
            child_pid,
            reader_task: Some(reader_task),
            writer_task: Some(writer_task),
            osc52: Osc52Scanner::new(),
            event_tx,
        })
    }

    pub fn pane_id(&self) -> PaneId {
        self.pane_id
    }

    pub fn title(&self) -> &str {
        &self.title
    }

    pub fn size(&self) -> (u16, u16) {
        (self.cols, self.rows)
    }

    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn scrollback_len(&self) -> usize {
        self.scrollback_len
    }

    pub fn max_scrollback(&self) -> usize {
        self.max_scrollback
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn clear_dirty(&mut self) {
        self.dirty = false;
    }

    pub fn child_pid(&self) -> Option<u32> {
        self.child_pid
    }

    pub fn parser(&self) -> &vt100::Parser<PaneCallbacks> {
        &self.parser
    }

    pub fn parser_mut(&mut self) -> &mut vt100::Parser<PaneCallbacks> {
        &mut self.parser
    }

    /// Returns `true` if a foreground process other than the root shell holds the PTY.
    pub fn is_busy(&self) -> bool {
        let Some(shell_pid) = self.child_pid else {
            return false;
        };
        let Some(master) = &self.master else {
            return false;
        };
        match master.process_group_leader() {
            Some(fg_pgrp) if fg_pgrp > 0 => fg_pgrp as u32 != shell_pid,
            _ => false,
        }
    }

    /// Returns terminal mode flags relevant to client input encoding and mouse handling.
    pub fn mode_flags(&self) -> PaneModeFlags {
        map_vt100_modes(self.parser.screen())
    }

    /// Feeds raw PTY output bytes into the VT100 parser and OSC 52 scanner.
    ///
    /// When the user is scrolled up into history (`scroll_offset > 0`), the viewport offset is
    /// automatically compensated by the number of newly appended scrollback lines so the visible
    /// log lines remain frozen in place.
    pub fn feed_output(&mut self, bytes: &[u8]) -> Vec<String> {
        let copied = self.osc52.feed(bytes);
        for data_base64 in &copied {
            let _ = self
                .event_tx
                .try_send(PaneEvent::ClipboardCopy(self.pane_id, data_base64.clone()));
        }

        let before_len = if self.scroll_offset > 0 {
            measure_scrollback_len(&mut self.parser)
        } else {
            0
        };

        self.parser.process(bytes);

        if let Some(new_title) = self.parser.callbacks_mut().title.take() {
            self.title = new_title;
        }

        // `vt100::Grid::scroll_up` automatically increments `scrollback_offset` when
        // `scrollback_offset > 0`, keeping the viewport pinned. Read it back directly first,
        // and only apply any remaining delta if needed (avoiding double-compensation).
        let parser_offset = self.parser.screen().scrollback();
        let after_len = measure_scrollback_len(&mut self.parser);
        if self.scroll_offset > 0 {
            let expected = if parser_offset > self.scroll_offset {
                parser_offset
            } else {
                let delta_lines = after_len.saturating_sub(before_len);
                self.scroll_offset.saturating_add(delta_lines)
            };
            self.scroll_offset = expected.min(after_len);
            self.parser.screen_mut().set_scrollback(self.scroll_offset);
        } else {
            self.scroll_offset = 0;
        }

        self.scrollback_len = after_len;
        self.dirty = true;
        copied
    }

    /// Sends raw input bytes to the child PTY via the bounded writer channel.
    ///
    /// Automatically snaps back to the live bottom (`scroll_offset = 0`) when typing on the
    /// normal screen while scrolled up.
    pub fn write_input(&mut self, bytes: &[u8]) -> Result<(), EngineError> {
        if self.scroll_offset > 0 && !self.parser.screen().alternate_screen() {
            self.scroll_offset = 0;
            self.parser.screen_mut().set_scrollback(0);
            self.dirty = true;
        }
        self.send_to_writer(bytes.to_vec())
    }

    /// Handles a scroll gesture (`delta < 0` scrolls up into history; `delta > 0` scrolls down).
    ///
    /// - When the child app enabled mouse tracking, forwards wheel events using its encoding.
    /// - When on the alternate screen *without* mouse tracking (e.g. `less`, `man`, `vim`),
    ///   never emits raw SGR sequences; optionally translates to Up/Down arrow keys if
    ///   `alt_screen_scroll_fallback` is enabled.
    /// - Otherwise, scrolls the local VT100 scrollback buffer.
    pub fn scroll(
        &mut self,
        delta: i32,
        rel_col: Option<u16>,
        rel_row: Option<u16>,
    ) -> Result<(), EngineError> {
        if delta == 0 {
            return Ok(());
        }

        let steps = (delta.unsigned_abs() as usize).min(MAX_SCROLL_EVENTS_PER_CALL);
        let screen = self.parser.screen();
        let mouse_mode = screen.mouse_protocol_mode();

        if mouse_mode != vt100::MouseProtocolMode::None {
            let button: u8 = if delta < 0 { 64 } else { 65 };
            let col = rel_col.unwrap_or(0).saturating_add(1);
            let row = rel_row.unwrap_or(0).saturating_add(1);
            let encoded = encode_wheel_event(screen.mouse_protocol_encoding(), button, col, row);
            let mut payload = Vec::with_capacity(encoded.len() * steps);
            for _ in 0..steps {
                payload.extend_from_slice(&encoded);
            }
            return self.send_to_writer(payload);
        }

        if screen.alternate_screen() {
            if self.alt_screen_scroll_fallback {
                let seq: &[u8] = match (delta < 0, screen.application_cursor()) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1b[A",
                    (false, true) => b"\x1bOB",
                    (false, false) => b"\x1b[B",
                };
                let mut payload = Vec::with_capacity(seq.len() * steps);
                for _ in 0..steps {
                    payload.extend_from_slice(seq);
                }
                return self.send_to_writer(payload);
            }
            return Ok(());
        }

        self.scrollback_len = measure_scrollback_len(&mut self.parser);
        if delta < 0 {
            self.scroll_offset = self
                .scroll_offset
                .saturating_add(delta.unsigned_abs() as usize)
                .min(self.scrollback_len);
        } else {
            self.scroll_offset = self.scroll_offset.saturating_sub(delta as usize);
        }
        self.parser.screen_mut().set_scrollback(self.scroll_offset);
        self.dirty = true;
        Ok(())
    }

    /// Jumps directly to a clamped scrollback offset (`0` = live bottom).
    pub fn scroll_to_offset(&mut self, offset: usize) {
        self.scrollback_len = measure_scrollback_len(&mut self.parser);
        self.scroll_offset = offset.min(self.scrollback_len);
        self.parser.screen_mut().set_scrollback(self.scroll_offset);
        self.dirty = true;
    }

    /// Resizes both the underlying PTY and the VT100 parser to `cols x rows`.
    /// Zero-sized requests are ignored.
    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), EngineError> {
        if cols == 0 || rows == 0 {
            return Ok(());
        }
        if let Some(master) = &self.master {
            master
                .resize(PtySize {
                    rows,
                    cols,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| EngineError::PtyResize(e.to_string()))?;
        }
        self.parser.screen_mut().set_size(rows, cols);
        self.cols = cols;
        self.rows = rows;
        self.scrollback_len = measure_scrollback_len(&mut self.parser);
        self.scroll_offset = self.scroll_offset.min(self.scrollback_len);
        self.parser.screen_mut().set_scrollback(self.scroll_offset);
        self.dirty = true;
        Ok(())
    }

    /// Gracefully terminates the child process, releases the PTY master to unblock the reader
    /// thread, joins background I/O tasks, and reaps the child to prevent zombie processes.
    pub async fn shutdown(&mut self) -> Option<u32> {
        self.writer_tx.take();

        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            drop(self.master.take());

            let exit_code = tokio::task::spawn_blocking(move || {
                child.wait().ok().map(|status| status.exit_code())
            })
            .await
            .ok()
            .flatten();

            if let Some(handle) = self.reader_task.take() {
                let _ = handle.await;
            }
            if let Some(handle) = self.writer_task.take() {
                let _ = handle.await;
            }
            return exit_code;
        }

        drop(self.master.take());
        if let Some(handle) = self.reader_task.take() {
            let _ = handle.await;
        }
        if let Some(handle) = self.writer_task.take() {
            let _ = handle.await;
        }
        None
    }

    fn send_to_writer(&self, data: Vec<u8>) -> Result<(), EngineError> {
        let Some(tx) = &self.writer_tx else {
            return Err(EngineError::WriterClosed);
        };
        match tx.try_send(data) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(EngineError::WriterFull),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(EngineError::WriterClosed),
        }
    }
}

impl Drop for PtyPane {
    fn drop(&mut self) {
        self.writer_tx.take();
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            drop(self.master.take());
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(move || {
                    let _ = child.wait();
                });
            } else {
                let _ = child.wait();
            }
        } else {
            drop(self.master.take());
        }
    }
}

fn encode_wheel_event(
    encoding: vt100::MouseProtocolEncoding,
    button: u8,
    col: u16,
    row: u16,
) -> Vec<u8> {
    match encoding {
        vt100::MouseProtocolEncoding::Sgr => format!("\x1b[<{button};{col};{row}M").into_bytes(),
        vt100::MouseProtocolEncoding::Default => {
            let cb = button.saturating_add(32);
            let cx = col.clamp(1, 223) as u8 + 32;
            let cy = row.clamp(1, 223) as u8 + 32;
            vec![0x1b, b'[', b'M', cb, cx, cy]
        }
        vt100::MouseProtocolEncoding::Utf8 => {
            let mut out = vec![0x1b, b'[', b'M'];
            let cb = char::from(button.saturating_add(32));
            let cx = char::from_u32(u32::from(col.clamp(1, 2015)) + 32).unwrap_or('!');
            let cy = char::from_u32(u32::from(row.clamp(1, 2015)) + 32).unwrap_or('!');
            let mut buf = [0u8; 4];
            out.extend_from_slice(cb.encode_utf8(&mut buf).as_bytes());
            out.extend_from_slice(cx.encode_utf8(&mut buf).as_bytes());
            out.extend_from_slice(cy.encode_utf8(&mut buf).as_bytes());
            out
        }
    }
}

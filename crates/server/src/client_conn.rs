//! Cancel-safe per-client Unix socket reader and writer tasks.
//!
//! `codec::read_msg` is NOT cancel-safe and must never be polled directly inside
//! `tokio::select!`. Instead, each accepted connection is split into dedicated
//! read and write tasks communicating with the hub over bounded channels.

use rmux_protocol::{read_msg, write_msg, ClientId, ClientMsg, ServerMsg};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::sync::mpsc;

/// Bounded outbound message queue capacity per connected client.
pub const CLIENT_OUTBOUND_CAP: usize = 128;

/// Cancel-safe events delivered from client I/O tasks to the central server hub.
#[derive(Debug)]
pub enum HubEvent {
    ClientConnected {
        client_id: ClientId,
        tx: ClientSender,
    },
    ClientMessage {
        client_id: ClientId,
        msg: ClientMsg,
    },
    ClientDisconnected {
        client_id: ClientId,
    },
}

/// Result of attempting a non-blocking send to a client's outbound queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendStatus {
    Sent,
    Full,
    Closed,
}

#[derive(Debug)]
enum OutboundItem {
    Msg(ServerMsg),
    Close,
}

/// Cheaply cloneable, non-blocking sender handle toward a client's write task.
#[derive(Debug, Clone)]
pub struct ClientSender {
    tx: mpsc::Sender<OutboundItem>,
}

impl ClientSender {
    /// Attempts to enqueue `msg` without blocking the hub loop.
    pub fn try_send(&self, msg: ServerMsg) -> SendStatus {
        match self.tx.try_send(OutboundItem::Msg(msg)) {
            Ok(()) => SendStatus::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => SendStatus::Full,
            Err(mpsc::error::TrySendError::Closed(_)) => SendStatus::Closed,
        }
    }

    /// Attempts to enqueue `msg` followed by a clean socket shutdown sentinel.
    pub fn send_and_close(&self, msg: Option<ServerMsg>) {
        if let Some(msg) = msg {
            let _ = self.tx.try_send(OutboundItem::Msg(msg));
        }
        let _ = self.tx.try_send(OutboundItem::Close);
    }

    /// Requests that the write task flush any previously queued messages and shut down.
    pub fn close(&self) {
        let _ = self.tx.try_send(OutboundItem::Close);
    }
}

/// Splits `stream` into dedicated read and write tasks and returns the client's sender handle.
///
/// The caller must send [`HubEvent::ClientConnected`] to the hub **before** calling this
/// function (or before reading starts) so ordering is preserved. To guarantee that strictly,
/// this function sends `ClientConnected` first on `hub_tx` and only then spawns the read task.
pub async fn start_client_connection(
    client_id: ClientId,
    stream: UnixStream,
    hub_tx: mpsc::Sender<HubEvent>,
) {
    let (mut read_half, mut write_half) = stream.into_split();
    let (out_tx, mut out_rx) = mpsc::channel::<OutboundItem>(CLIENT_OUTBOUND_CAP);
    let sender = ClientSender { tx: out_tx };

    if hub_tx
        .send(HubEvent::ClientConnected {
            client_id,
            tx: sender,
        })
        .await
        .is_err()
    {
        return;
    }

    // Write task: drains queued ServerMsg frames and flushes cleanly on Close sentinel.
    tokio::spawn(async move {
        while let Some(item) = out_rx.recv().await {
            match item {
                OutboundItem::Msg(msg) => {
                    if let Err(err) = write_msg(&mut write_half, &msg).await {
                        tracing::debug!(
                            client = client_id.0,
                            error = %err,
                            "client write task stopped"
                        );
                        break;
                    }
                }
                OutboundItem::Close => {
                    let _ = write_half.shutdown().await;
                    break;
                }
            }
        }
    });

    // Read task: reads complete ClientMsg frames and forwards them to the hub.
    tokio::spawn(async move {
        loop {
            match read_msg::<_, ClientMsg>(&mut read_half).await {
                Ok(Some(msg)) => {
                    if hub_tx
                        .send(HubEvent::ClientMessage { client_id, msg })
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Ok(None) => {
                    tracing::debug!(client = client_id.0, "client closed connection cleanly");
                    break;
                }
                Err(err) => {
                    tracing::debug!(
                        client = client_id.0,
                        error = %err,
                        "client read task stopped with error"
                    );
                    break;
                }
            }
        }
        let _ = hub_tx
            .send(HubEvent::ClientDisconnected { client_id })
            .await;
    });
}

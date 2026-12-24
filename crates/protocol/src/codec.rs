//! Async length-prefixed framing codec (`u32` big-endian length + `postcard` payload).

use std::io;

use serde::de::DeserializeOwned;
use serde::Serialize;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Maximum permitted frame payload size (4 MiB) to guard against malformed inputs and OOM.
pub const MAX_FRAME_SIZE: usize = 4 * 1024 * 1024;

/// Errors returned while encoding, decoding, or transferring framed protocol messages.
#[derive(Debug, Error)]
pub enum CodecError {
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    #[error("failed to serialize message: {0}")]
    Serialize(postcard::Error),
    #[error("failed to deserialize message: {0}")]
    Deserialize(postcard::Error),
    #[error("frame payload too large: {size} bytes (max {max} bytes)")]
    FrameTooLarge { size: usize, max: usize },
    #[error("unexpected end of stream while reading frame")]
    UnexpectedEof,
}

/// Serializes `msg` with `postcard` and writes a `[u32 BE len][payload]` frame, then flushes.
///
/// Rejects payloads larger than [`MAX_FRAME_SIZE`] before writing the frame header.
pub async fn write_msg<W, T>(writer: &mut W, msg: &T) -> Result<(), CodecError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    let payload = postcard::to_allocvec(msg).map_err(CodecError::Serialize)?;
    if payload.len() > MAX_FRAME_SIZE {
        return Err(CodecError::FrameTooLarge {
            size: payload.len(),
            max: MAX_FRAME_SIZE,
        });
    }

    let len = u32::try_from(payload.len()).map_err(|_| CodecError::FrameTooLarge {
        size: payload.len(),
        max: MAX_FRAME_SIZE,
    })?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(&payload).await?;
    writer.flush().await?;
    Ok(())
}

/// Reads and deserializes a single `[u32 BE len][payload]` frame.
///
/// - Returns `Ok(None)` on a clean EOF at byte 0 of the 4-byte length prefix.
/// - Returns `Err(CodecError::UnexpectedEof)` if EOF occurs mid-header (bytes 1..3) or mid-payload.
/// - Returns `Err(CodecError::FrameTooLarge)` before allocating the payload buffer if the
///   declared length exceeds [`MAX_FRAME_SIZE`].
pub async fn read_msg<R, T>(reader: &mut R) -> Result<Option<T>, CodecError>
where
    R: AsyncRead + Unpin,
    T: DeserializeOwned,
{
    let mut header = [0u8; 4];
    let mut read = 0usize;
    while read < header.len() {
        let n = reader.read(&mut header[read..]).await?;
        if n == 0 {
            return if read == 0 {
                Ok(None)
            } else {
                Err(CodecError::UnexpectedEof)
            };
        }
        read += n;
    }

    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME_SIZE {
        return Err(CodecError::FrameTooLarge {
            size: len,
            max: MAX_FRAME_SIZE,
        });
    }

    let mut payload = vec![0u8; len];
    match reader.read_exact(&mut payload).await {
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
            return Err(CodecError::UnexpectedEof);
        }
        Err(err) => return Err(CodecError::Io(err)),
    }

    let msg = postcard::from_bytes(&payload).map_err(CodecError::Deserialize)?;
    Ok(Some(msg))
}

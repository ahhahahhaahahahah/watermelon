//! Frame encoding and decoding.

use prost::Message;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::proto::Frame;

/// Hard limit on a single frame. Snapshots are the largest legitimate message
/// and stay well below this.
pub const MAX_FRAME_BYTES: u32 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum FrameError {
    #[error("frame exceeds the maximum size")]
    TooLarge,
    #[error("connection closed")]
    Closed,
    #[error("io error: {0}")]
    Io(String),
    #[error("decode error: {0}")]
    Decode(String),
}

pub async fn read_frame<R>(reader: &mut R) -> Result<Frame, FrameError>
where
    R: AsyncRead + Unpin,
{
    let mut length = [0u8; 4];
    match reader.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Err(FrameError::Closed)
        }
        Err(error) => return Err(FrameError::Io(error.to_string())),
    }
    let length = u32::from_le_bytes(length);
    if length == 0 {
        return Err(FrameError::Decode("empty frame".to_string()));
    }
    if length > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    let mut buffer = vec![0u8; length as usize];
    reader
        .read_exact(&mut buffer)
        .await
        .map_err(|error| FrameError::Io(error.to_string()))?;
    Frame::decode(buffer.as_slice()).map_err(|error| FrameError::Decode(error.to_string()))
}

pub async fn write_frame<W>(writer: &mut W, frame: &Frame) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let mut buffer = Vec::with_capacity(frame.encoded_len());
    frame
        .encode(&mut buffer)
        .map_err(|error| FrameError::Decode(error.to_string()))?;
    if buffer.len() as u64 > MAX_FRAME_BYTES as u64 {
        return Err(FrameError::TooLarge);
    }
    writer
        .write_all(&(buffer.len() as u32).to_le_bytes())
        .await
        .map_err(|error| FrameError::Io(error.to_string()))?;
    writer
        .write_all(&buffer)
        .await
        .map_err(|error| FrameError::Io(error.to_string()))?;
    writer
        .flush()
        .await
        .map_err(|error| FrameError::Io(error.to_string()))
}

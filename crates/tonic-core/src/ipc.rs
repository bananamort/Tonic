use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Maximum length-prefixed control socket frame size (64 KiB).
pub const MAX_FRAME_LEN: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GraphicsMode {
    Minimal,
    CpuRender,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ControlRequest {
    Status,
    Launch {
        place_id: u64,
        job_id: Option<String>,
    },
    Leave,
    SetMode {
        mode: GraphicsMode,
    },
    Screenshot,
    Shutdown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ControlResponse {
    Ok { mode: GraphicsMode, pid: u32 },
    Error { message: String },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IpcError {
    #[error("frame length {0} exceeds {MAX_FRAME_LEN} bytes")]
    FrameTooLarge(usize),
    #[error("invalid JSON payload: {0}")]
    InvalidPayload(String),
}

/// Encodes a serializable message as `[u32 big-endian length][JSON bytes]`.
pub fn encode_frame<T: Serialize>(msg: &T) -> Result<Vec<u8>, IpcError> {
    let json = serde_json::to_vec(msg).map_err(|e| IpcError::InvalidPayload(e.to_string()))?;
    if json.len() > MAX_FRAME_LEN {
        return Err(IpcError::FrameTooLarge(json.len()));
    }
    let len = json.len() as u32;
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

/// Attempts to decode one `[u32 big-endian length][JSON bytes]` frame from `buf`.
/// Returns `Ok(None)` when `buf` does not yet contain a complete frame.
pub fn decode_frame<T: for<'de> Deserialize<'de>>(
    buf: &[u8],
) -> Result<Option<(T, usize)>, IpcError> {
    if buf.len() < 4 {
        return Ok(None);
    }
    let len = u32::from_be_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
    if len > MAX_FRAME_LEN {
        return Err(IpcError::FrameTooLarge(len));
    }
    let total = 4 + len;
    if buf.len() < total {
        return Ok(None);
    }
    let msg = serde_json::from_slice(&buf[4..total])
        .map_err(|e| IpcError::InvalidPayload(e.to_string()))?;
    Ok(Some((msg, total)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_control_frame() {
        let req = ControlRequest::Launch {
            place_id: 1818,
            job_id: Some("srv-1".to_string()),
        };
        let bytes = encode_frame(&req).unwrap();
        assert_eq!(decode_frame::<ControlRequest>(&bytes[..2]).unwrap(), None);
        let (decoded, consumed) = decode_frame::<ControlRequest>(&bytes).unwrap().unwrap();
        assert_eq!(decoded, req);
        assert_eq!(consumed, bytes.len());
    }

    #[test]
    fn rejects_oversized_frame_header() {
        let header = ((MAX_FRAME_LEN as u32) + 1).to_be_bytes();
        assert_eq!(
            decode_frame::<ControlRequest>(&header),
            Err(IpcError::FrameTooLarge(MAX_FRAME_LEN + 1))
        );
    }
}

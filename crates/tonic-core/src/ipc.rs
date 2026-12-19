use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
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
    /// Acknowledgement for a command. Kept unchanged for backward
    /// compatibility with existing `{status:"ok", mode, pid}` peers.
    Ok {
        mode: GraphicsMode,
        pid: u32,
    },
    /// Structured answer to [`ControlRequest::Status`]: process identity,
    /// resolved runtime tuning, game activity, uptime and Linux RSS.
    Status {
        pid: u32,
        mode: GraphicsMode,
        fps: u16,
        state: String,
        #[serde(default)]
        place_id: Option<u64>,
        uptime_ms: u64,
        #[serde(default)]
        rss_kib: Option<u64>,
        #[serde(default)]
        peak_rss_kib: Option<u64>,
    },
    /// Answer to [`ControlRequest::Screenshot`]: owner-only PNG written under
    /// `<profile>/screenshots/`. The image itself stays on disk; only its
    /// path, dimensions and byte count cross the control socket.
    Screenshot {
        path: String,
        width: u32,
        height: u32,
        bytes: u64,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum IpcError {
    #[error("frame length {0} exceeds {MAX_FRAME_LEN} bytes")]
    FrameTooLarge(usize),
    #[error("invalid JSON payload: {0}")]
    InvalidPayload(String),
    #[error("frame I/O error: {0}")]
    Io(String),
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

/// Reads one length-prefixed frame from `reader`.
///
/// Returns `Ok(None)` on a clean EOF before any header byte. An oversized
/// length header is rejected before allocating or reading the payload. A
/// truncated header or payload is an error, and malformed JSON is surfaced as
/// [`IpcError::InvalidPayload`].
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<Option<T>, IpcError> {
    let mut header = [0u8; 4];
    let mut filled = 0;
    while filled < header.len() {
        match reader.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => return Err(IpcError::InvalidPayload("truncated frame header".into())),
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(IpcError::Io(e.to_string())),
        }
    }
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(IpcError::FrameTooLarge(len));
    }
    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            IpcError::InvalidPayload("truncated frame payload".into())
        } else {
            IpcError::Io(e.to_string())
        }
    })?;
    let msg =
        serde_json::from_slice(&payload).map_err(|e| IpcError::InvalidPayload(e.to_string()))?;
    Ok(Some(msg))
}

/// Writes one length-prefixed frame and flushes it.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), IpcError> {
    let frame = encode_frame(msg)?;
    writer
        .write_all(&frame)
        .map_err(|e| IpcError::Io(e.to_string()))?;
    writer.flush().map_err(|e| IpcError::Io(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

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

    #[test]
    fn a_status_response_roundtrips_structurally() {
        let resp = ControlResponse::Status {
            pid: 4321,
            mode: GraphicsMode::CpuRender,
            fps: 12,
            state: "in_game".into(),
            place_id: Some(1818),
            uptime_ms: 1500,
            rss_kib: Some(1024),
            peak_rss_kib: Some(2048),
        };
        let bytes = encode_frame(&resp).unwrap();
        let (decoded, consumed) = decode_frame::<ControlResponse>(&bytes).unwrap().unwrap();
        assert_eq!(decoded, resp);
        assert_eq!(consumed, bytes.len());
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["status"], "status");
        assert_eq!(json["mode"], "cpu-render");
        assert_eq!(json["pid"], 4321);
        assert_eq!(json["fps"], 12);
        assert_eq!(json["state"], "in_game");
        assert_eq!(json["place_id"], 1818);
        assert_eq!(json["uptime_ms"], 1500);
        assert_eq!(json["rss_kib"], 1024);
        assert_eq!(json["peak_rss_kib"], 2048);
    }

    #[test]
    fn a_screenshot_response_roundtrips_structurally() {
        let resp = ControlResponse::Screenshot {
            path: "/tmp/profile/screenshots/screenshot-1.png".into(),
            width: 1280,
            height: 720,
            bytes: 12345,
        };
        let bytes = encode_frame(&resp).unwrap();
        let (decoded, consumed) = decode_frame::<ControlResponse>(&bytes).unwrap().unwrap();
        assert_eq!(decoded, resp);
        assert_eq!(consumed, bytes.len());
        let json = serde_json::to_value(&resp).unwrap();
        assert_eq!(json["status"], "screenshot");
        assert_eq!(json["path"], "/tmp/profile/screenshots/screenshot-1.png");
        assert_eq!(json["width"], 1280);
        assert_eq!(json["height"], 720);
        assert_eq!(json["bytes"], 12345);
    }

    #[test]
    fn legacy_ok_response_still_decodes() {
        let legacy = br#"{"status":"ok","mode":"minimal","pid":42}"#;
        let resp: ControlResponse = serde_json::from_slice(legacy).unwrap();
        assert_eq!(
            resp,
            ControlResponse::Ok {
                mode: GraphicsMode::Minimal,
                pid: 42
            }
        );
        let encoded = serde_json::to_string(&resp).unwrap();
        assert_eq!(
            serde_json::from_str::<ControlResponse>(&encoded).unwrap(),
            resp
        );
    }

    #[test]
    fn read_frame_decodes_successive_frames_and_clean_eof() {
        let first = ControlRequest::Status;
        let second = ControlRequest::Shutdown;
        let mut bytes = encode_frame(&first).unwrap();
        bytes.extend_from_slice(&encode_frame(&second).unwrap());
        let mut cursor = Cursor::new(bytes);
        assert_eq!(
            read_frame::<_, ControlRequest>(&mut cursor).unwrap(),
            Some(first)
        );
        assert_eq!(
            read_frame::<_, ControlRequest>(&mut cursor).unwrap(),
            Some(second)
        );
        assert_eq!(read_frame::<_, ControlRequest>(&mut cursor).unwrap(), None);
    }

    #[test]
    fn read_frame_rejects_truncated_malformed_and_oversized_frames() {
        let truncated_header = [0u8, 0, 0];
        assert!(matches!(
            read_frame::<_, ControlRequest>(&mut Cursor::new(truncated_header)),
            Err(IpcError::InvalidPayload(_))
        ));

        let mut truncated_payload = 8u32.to_be_bytes().to_vec();
        truncated_payload.extend_from_slice(b"{}");
        assert!(matches!(
            read_frame::<_, ControlRequest>(&mut Cursor::new(truncated_payload)),
            Err(IpcError::InvalidPayload(_))
        ));

        let mut malformed = 3u32.to_be_bytes().to_vec();
        malformed.extend_from_slice(b"not");
        assert!(matches!(
            read_frame::<_, ControlRequest>(&mut Cursor::new(malformed)),
            Err(IpcError::InvalidPayload(_))
        ));

        // The oversized header is rejected from the four header bytes alone;
        // the cursor has no payload to read.
        let oversized = ((MAX_FRAME_LEN as u32) + 1).to_be_bytes();
        assert_eq!(
            read_frame::<_, ControlRequest>(&mut Cursor::new(oversized)),
            Err(IpcError::FrameTooLarge(MAX_FRAME_LEN + 1))
        );
    }

    #[test]
    fn write_frame_roundtrips_through_read_frame() {
        let msg = ControlResponse::Error {
            message: "no".into(),
        };
        let mut out = Vec::new();
        write_frame(&mut out, &msg).unwrap();
        assert_eq!(
            read_frame::<_, ControlResponse>(&mut Cursor::new(out)).unwrap(),
            Some(msg)
        );
    }
}

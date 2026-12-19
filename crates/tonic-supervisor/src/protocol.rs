//! Supervisor admin IPC and worker control socket client helpers.
//!
//! The admin socket reuses the same length-prefixed JSON framing as the
//! per-instance runtime socket (`tonic_core::ipc`). Status responses expose
//! only process/state metadata; proxy URLs, cookie values, and WG material are
//! never fields here.

use crate::restart::RestartPolicy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use tonic_core::ipc::{read_frame, write_frame, ControlRequest, ControlResponse};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceSummary {
    pub name: String,
    pub state: String,
    pub pid: Option<u32>,
    pub restarts: u32,
    pub restart_policy: RestartPolicy,
    pub max_retries: Option<u32>,
    pub desired_running: bool,
    pub proxy_configured: bool,
    #[serde(default)]
    pub device_profile: String,
    #[serde(default)]
    pub netns: Option<String>,
    #[serde(default)]
    pub last_exit_code: Option<i32>,
    #[serde(default)]
    pub last_exit_signal: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum AdminRequest {
    List,
    Status {
        name: String,
    },
    Launch {
        name: String,
        place_id: u64,
        #[serde(default)]
        job_id: Option<String>,
    },
    Leave {
        name: String,
    },
    Screenshot {
        name: String,
    },
    Shutdown {
        name: String,
    },
    StopAll,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AdminResponse {
    List {
        instances: Vec<InstanceSummary>,
    },
    Status {
        instance: InstanceSummary,
        #[serde(default)]
        worker: Option<ControlResponse>,
    },
    Worker {
        response: ControlResponse,
    },
    Ok {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        worker: Option<ControlResponse>,
    },
    Error {
        message: String,
    },
}

/// Send one worker control request and read one response with a timeout.
pub fn send_control_timeout(
    socket: &Path,
    request: &ControlRequest,
    timeout: Duration,
) -> Result<ControlResponse, String> {
    let mut stream = tonic_core::socket::connect(socket)?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set read timeout on {}: {e}", socket.display()))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set write timeout on {}: {e}", socket.display()))?;
    write_frame(&mut stream, request)
        .map_err(|e| format!("write control request to {}: {e}", socket.display()))?;
    match read_frame::<_, ControlResponse>(&mut stream)
        .map_err(|e| format!("read control response from {}: {e}", socket.display()))?
    {
        Some(response) => Ok(response),
        None => Err(format!(
            "control socket {} closed without a response",
            socket.display()
        )),
    }
}

pub fn send_admin(socket: &Path, request: &AdminRequest) -> Result<AdminResponse, String> {
    let mut stream = tonic_core::socket::connect(socket)?;
    let timeout = Duration::from_secs(5);
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("set read timeout on {}: {e}", socket.display()))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("set write timeout on {}: {e}", socket.display()))?;
    write_frame(&mut stream, request)
        .map_err(|e| format!("write admin request to {}: {e}", socket.display()))?;
    match read_frame::<_, AdminResponse>(&mut stream)
        .map_err(|e| format!("read admin response from {}: {e}", socket.display()))?
    {
        Some(response) => Ok(response),
        None => Err(format!(
            "supervisor socket {} closed without a response",
            socket.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonic_core::ipc::{decode_frame, encode_frame, GraphicsMode};

    #[test]
    fn admin_requests_and_responses_roundtrip() {
        let requests = [
            AdminRequest::List,
            AdminRequest::Status {
                name: "alpha".into(),
            },
            AdminRequest::Launch {
                name: "alpha".into(),
                place_id: 1818,
                job_id: None,
            },
            AdminRequest::Leave {
                name: "alpha".into(),
            },
            AdminRequest::Screenshot {
                name: "alpha".into(),
            },
            AdminRequest::Shutdown {
                name: "alpha".into(),
            },
            AdminRequest::StopAll,
        ];
        for req in requests {
            let bytes = encode_frame(&req).unwrap();
            let (decoded, consumed) = decode_frame::<AdminRequest>(&bytes).unwrap().unwrap();
            assert_eq!(decoded, req);
            assert_eq!(consumed, bytes.len());
        }
        let summary = InstanceSummary {
            name: "alpha".into(),
            state: "running".into(),
            pid: Some(123),
            restarts: 1,
            restart_policy: RestartPolicy::OnFailure,
            max_retries: Some(3),
            desired_running: true,
            proxy_configured: true,
            device_profile: "galaxy-s23".into(),
            netns: Some("ns-a".into()),
            last_exit_code: Some(0),
            last_exit_signal: None,
        };
        let response = AdminResponse::Status {
            instance: summary,
            worker: Some(ControlResponse::Status {
                pid: 123,
                mode: GraphicsMode::Minimal,
                fps: 5,
                state: "in_game".into(),
                place_id: Some(1818),
                uptime_ms: 100,
                rss_kib: Some(512),
                peak_rss_kib: Some(1024),
            }),
        };
        let bytes = encode_frame(&response).unwrap();
        let (decoded, _) = decode_frame::<AdminResponse>(&bytes).unwrap().unwrap();
        assert_eq!(decoded, response);
        let json = serde_json::to_string(&response).unwrap();
        assert!(!json.contains("proxy.example"));
        assert!(json.contains("proxy_configured"));

        let shot = AdminResponse::Worker {
            response: ControlResponse::Screenshot {
                path: "/tmp/root/alpha/screenshots/shot.png".into(),
                width: 1280,
                height: 720,
                bytes: 4096,
            },
        };
        let bytes = encode_frame(&shot).unwrap();
        let (decoded, _) = decode_frame::<AdminResponse>(&bytes).unwrap().unwrap();
        assert_eq!(decoded, shot);
    }
}

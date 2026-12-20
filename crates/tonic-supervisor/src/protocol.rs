//! Supervisor admin IPC and worker control socket client helpers.
//!
//! The admin socket reuses the same length-prefixed JSON framing as the
//! per-instance runtime socket (`tonic_core::ipc`). Status responses expose
//! only process/state metadata; proxy URLs, cookie values, launch/access codes,
//! and WG material are never fields here.

use crate::config::InstanceConfig;
use crate::restart::RestartPolicy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use tonic_core::ipc::{
    read_frame, write_frame, ControlRequest, ControlResponse, GraphicsMode, MouseAction,
};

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
        #[serde(default)]
        access_code: Option<String>,
        #[serde(default)]
        link_code: Option<String>,
    },
    Leave {
        name: String,
    },
    SetMode {
        name: String,
        mode: GraphicsMode,
    },
    Screenshot {
        name: String,
    },
    Shutdown {
        name: String,
    },
    Start {
        name: String,
    },
    Restart {
        name: String,
    },
    Add {
        config: Box<InstanceConfig>,
    },
    Remove {
        name: String,
    },
    SendKey {
        name: String,
        evdev_code: i32,
        down: bool,
        #[serde(default)]
        modifiers: i32,
    },
    SendMouse {
        name: String,
        action: MouseAction,
        x: f32,
        y: f32,
        #[serde(default)]
        dx: f32,
        #[serde(default)]
        dy: f32,
        #[serde(default)]
        button: i32,
        #[serde(default)]
        wheel: f32,
    },
    SendText {
        name: String,
        text: String,
        #[serde(default)]
        submit: bool,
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
    // Restart/remove may wait out the supervisor's stop timeout before
    // replying, so allow longer than the default five seconds here.
    let timeout = Duration::from_secs(15);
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
    use crate::config::InstanceConfig;
    use crate::restart::RestartPolicy;
    use std::collections::BTreeMap;
    use tonic_core::ipc::{decode_frame, encode_frame, GraphicsMode, MouseAction};

    fn sample_instance() -> InstanceConfig {
        InstanceConfig {
            name: "gamma".into(),
            args: Vec::new(),
            proxy: None,
            netns: None,
            restart: RestartPolicy::Never,
            max_retries: None,
            backoff_ms: 250,
            max_backoff_ms: 10_000,
            flags: BTreeMap::new(),
            cookie_env: None,
            device_profile: None,
        }
    }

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
                job_id: Some("srv".into()),
                access_code: Some("access-secret".into()),
                link_code: Some("link-secret".into()),
            },
            AdminRequest::Leave {
                name: "alpha".into(),
            },
            AdminRequest::SetMode {
                name: "alpha".into(),
                mode: GraphicsMode::CpuRender,
            },
            AdminRequest::Screenshot {
                name: "alpha".into(),
            },
            AdminRequest::Shutdown {
                name: "alpha".into(),
            },
            AdminRequest::Start {
                name: "alpha".into(),
            },
            AdminRequest::Restart {
                name: "alpha".into(),
            },
            AdminRequest::Add {
                config: Box::new(sample_instance()),
            },
            AdminRequest::Remove {
                name: "alpha".into(),
            },
            AdminRequest::SendKey {
                name: "alpha".into(),
                evdev_code: 30,
                down: true,
                modifiers: 0,
            },
            AdminRequest::SendMouse {
                name: "alpha".into(),
                action: MouseAction::Move,
                x: 10.0,
                y: 20.0,
                dx: 1.5,
                dy: -2.5,
                button: 0,
                wheel: 0.0,
            },
            AdminRequest::SendMouse {
                name: "alpha".into(),
                action: MouseAction::Wheel,
                x: 10.0,
                y: 20.0,
                dx: 0.0,
                dy: 0.0,
                button: 0,
                wheel: 1.0,
            },
            AdminRequest::SendText {
                name: "alpha".into(),
                text: "héllo".into(),
                submit: true,
            },
            AdminRequest::StopAll,
        ];
        for req in requests {
            let bytes = encode_frame(&req).unwrap();
            let (decoded, consumed) = decode_frame::<AdminRequest>(&bytes).unwrap().unwrap();
            assert_eq!(decoded, req);
            assert_eq!(consumed, bytes.len());
        }
        let legacy: AdminRequest =
            serde_json::from_str(r#"{"cmd":"launch","name":"alpha","place_id":1818}"#).unwrap();
        assert_eq!(
            legacy,
            AdminRequest::Launch {
                name: "alpha".into(),
                place_id: 1818,
                job_id: None,
                access_code: None,
                link_code: None,
            }
        );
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

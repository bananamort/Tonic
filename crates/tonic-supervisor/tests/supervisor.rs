//! Offline Linux integration tests for the multi-instance supervisor.
//!
//! These use the `tonic-stub-worker` binary from this package, which exercises
//! the same owner-only control socket framing, `.lock` flock profile claim, and
//! environment layout as `tonic-runtime` without an APK, GPU, or network.

use nix::errno::Errno;
use nix::sys::signal::{kill as send_signal, Signal};
use nix::unistd::Pid;
use serde_json::{json, Value};
use std::fs::File;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};
use tonic_core::ipc::{read_frame, ControlRequest, ControlResponse, GraphicsMode, MAX_FRAME_LEN};
use tonic_supervisor::protocol::{
    send_admin, send_control_timeout, AdminRequest, AdminResponse, InstanceSummary,
};

// The stub binary is built alongside the supervisor binary when this package's
// tests are built; resolving it from the supervisor binary avoids relying on a
// hyphenated compile-time env name while still using Cargo's target directory.
fn supervisor_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_tonic-supervisor"))
}

fn stub_bin() -> PathBuf {
    if let Ok(path) = std::env::var("CARGO_BIN_EXE_tonic-stub-worker") {
        return PathBuf::from(path);
    }
    let sibling = supervisor_bin().with_file_name("tonic-stub-worker");
    assert!(
        sibling.exists(),
        "stub worker binary not found at {}",
        sibling.display()
    );
    sibling
}

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(tag: &str) -> Self {
        let base = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let path = base.join(format!("tc-sup-it-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct SupervisorRun {
    child: Child,
    pid: u32,
    admin_socket: PathBuf,
    out_path: PathBuf,
    err_path: PathBuf,
    exited: Option<ExitStatus>,
}

impl SupervisorRun {
    fn start(
        dir: &TestDir,
        root: &Path,
        manifest: &Path,
        extra_env: &[(&str, &str)],
        stop_timeout_ms: u64,
    ) -> Self {
        let out_path = dir.path.join("supervisor.out");
        let err_path = dir.path.join("supervisor.err");
        let out = File::create(&out_path).unwrap();
        let err = File::create(&err_path).unwrap();
        let mut command = Command::new(supervisor_bin());
        command
            .arg("--root")
            .arg(root)
            .arg("run")
            .arg("--config")
            .arg(manifest)
            .arg("--stop-timeout-ms")
            .arg(stop_timeout_ms.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err));
        command.env("ROBLOX_COOKIE", "cookie-super-secret");
        command.env("WG_CONF", "[Interface]\nPrivateKey = wg-private-secret=\n");
        for (key, value) in extra_env {
            command.env(key, value);
        }
        let child = command.spawn().expect("spawn tonic-supervisor");
        let pid = child.id();
        Self {
            child,
            pid,
            admin_socket: root.join("supervisor.sock"),
            out_path,
            err_path,
            exited: None,
        }
    }

    fn admin(&self, request: &AdminRequest) -> Result<AdminResponse, String> {
        send_admin(&self.admin_socket, request)
    }

    fn wait_for_running(&self, names: &[&str], timeout: Duration) -> Vec<InstanceSummary> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(AdminResponse::List { instances }) = self.admin(&AdminRequest::List) {
                let ready = names.iter().all(|name| {
                    instances.iter().any(|inst| {
                        inst.name == *name
                            && inst.state == "running"
                            && inst.pid.is_some()
                            && matches!(
                                self.admin(&AdminRequest::Status {
                                    name: (*name).to_string()
                                }),
                                Ok(AdminResponse::Status {
                                    worker: Some(ControlResponse::Status { .. }),
                                    ..
                                })
                            )
                    })
                });
                if ready {
                    return instances;
                }
            }
            assert!(
                Instant::now() < deadline,
                "instances {names:?} did not become running; stderr:\n{}",
                self.stderr()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_exit(&mut self, timeout: Duration) -> ExitStatus {
        let deadline = Instant::now() + timeout;
        loop {
            match self.child.try_wait().unwrap() {
                Some(status) => {
                    self.exited = Some(status);
                    return status;
                }
                None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                None => panic!(
                    "supervisor did not exit within {timeout:?}; stderr:\n{}",
                    self.stderr()
                ),
            }
        }
    }

    fn signal(&self, signal: Signal) {
        send_signal(Pid::from_raw(self.pid as i32), signal).expect("signal supervisor");
    }

    fn stdout(&self) -> String {
        std::fs::read_to_string(&self.out_path).unwrap_or_default()
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(&self.err_path).unwrap_or_default()
    }

    fn stop_all(mut self) -> ExitStatus {
        let _ = self.admin(&AdminRequest::StopAll);
        let status = self.wait_exit(Duration::from_secs(8));
        drop(self);
        status
    }
}

impl Drop for SupervisorRun {
    fn drop(&mut self) {
        if self.exited.is_some() {
            return;
        }
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        let _ = send_admin(&self.admin_socket, &AdminRequest::StopAll);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exited = Some(status);
                return;
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn cli(args: &[&str]) -> Output {
    Command::new(supervisor_bin())
        .args(args)
        .output()
        .expect("run tonic-supervisor CLI")
}

fn cli_json(args: &[&str]) -> Value {
    let mut with_json = args.to_vec();
    with_json.push("--json");
    let output = cli(&with_json);
    assert!(
        output.status.success(),
        "CLI {args:?} failed: status={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("CLI JSON output")
}

fn write_manifest(path: &Path, manifest: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(manifest).unwrap()).unwrap();
}

fn wait_until<F: FnMut() -> bool>(timeout: Duration, mut condition: F) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pid_gone(pid: u32) -> bool {
    matches!(
        send_signal(Pid::from_raw(pid as i32), None),
        Err(Errno::ESRCH)
    )
}

fn instance_status(run: &SupervisorRun, name: &str) -> (InstanceSummary, Option<ControlResponse>) {
    match run
        .admin(&AdminRequest::Status {
            name: name.to_string(),
        })
        .unwrap()
    {
        AdminResponse::Status { instance, worker } => (instance, worker),
        other => panic!("unexpected status response: {other:?}"),
    }
}

fn list_instances(run: &SupervisorRun) -> Vec<InstanceSummary> {
    match run.admin(&AdminRequest::List).unwrap() {
        AdminResponse::List { instances } => instances,
        other => panic!("unexpected list response: {other:?}"),
    }
}

fn direct_control(socket: &Path, request: &ControlRequest) -> ControlResponse {
    send_control_timeout(socket, request, Duration::from_secs(2)).expect("direct control IPC")
}

fn raw_error_response(socket: &Path, bytes: &[u8]) -> String {
    let mut stream = UnixStream::connect(socket).expect("connect raw socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream.write_all(bytes).unwrap();
    match read_frame::<_, ControlResponse>(&mut stream).unwrap() {
        Some(ControlResponse::Error { message }) => message,
        other => panic!("expected error response, got {other:?}"),
    }
}

fn raw_admin_error_response(socket: &Path, bytes: &[u8]) -> String {
    let mut stream = UnixStream::connect(socket).expect("connect admin raw socket");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    stream.write_all(bytes).unwrap();
    match read_frame::<_, AdminResponse>(&mut stream).unwrap() {
        Some(AdminResponse::Error { message }) => message,
        other => panic!("expected admin error response, got {other:?}"),
    }
}

fn mode_of(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn concurrent_instances_are_isolated_and_answer_independent_ipc() {
    let dir = TestDir::new("concurrent");
    let root = dir.path.join("root");
    let root_s = root.to_str().unwrap().to_string();
    let manifest_path = dir.path.join("manifest.json");
    let leak = "http://leakuser:leaksecret@leak.example:9999";
    let alpha_proxy = "socks5://user-a:secret-alpha@proxy-a.example:1080";
    let beta_proxy = "http://user-b:secret-beta@proxy-b.example:8080";

    write_manifest(
        &manifest_path,
        &json!({
            "worker": {
                "program": stub_bin().to_string_lossy(),
                "args": []
            },
            "instances": [
                {
                    "name": "alpha",
                    "args": ["--report", root.join("alpha/env-report.json").to_string_lossy()],
                    "cookie_env": "ROBLOX_COOKIE",
                    "device_profile": "pixel-7a",
                    "proxy": alpha_proxy,
                    "restart": "never",
                    "backoff_ms": 20,
                    "max_backoff_ms": 100,
                    "flags": { "DFIntTaskSchedulerTargetFps": "6" }
                },
                {
                    "name": "beta",
                    "args": ["--report", root.join("beta/env-report.json").to_string_lossy()],
                    "proxy": beta_proxy,
                    "restart": "never",
                    "backoff_ms": 20,
                    "max_backoff_ms": 100,
                    "flags": { "FFlagDebugDisableTelemetryV2Stat": "True" }
                },
                {
                    "name": "gamma",
                    "args": ["--report", root.join("gamma/env-report.json").to_string_lossy()],
                    "restart": "always",
                    "max_retries": 5,
                    "backoff_ms": 20,
                    "max_backoff_ms": 100
                }
            ]
        }),
    );

    let extra_env = [
        ("TONIC_PROXY", leak),
        ("ALL_PROXY", leak),
        ("HTTP_PROXY", leak),
        ("HTTPS_PROXY", leak),
        ("all_proxy", leak),
        ("http_proxy", leak),
        ("https_proxy", leak),
    ];
    let run = SupervisorRun::start(&dir, &root, &manifest_path, &extra_env, 1000);
    let instances = run.wait_for_running(&["alpha", "beta", "gamma"], Duration::from_secs(8));
    let names: Vec<&str> = instances.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, vec!["alpha", "beta", "gamma"]);
    assert_eq!(mode_of(&run.admin_socket), 0o600, "admin socket mode");
    // The supervisor canonicalizes the root; `/tmp` is a symlink on some hosts.
    let root_canon = std::fs::canonicalize(&root).unwrap();

    // Distinct instance directories, sockets, lock files, flags, and logs.
    let mut pids = Vec::new();
    let mut sockets = Vec::new();
    for (idx, name) in ["alpha", "beta", "gamma"].iter().enumerate() {
        let inst = root.join(name);
        assert!(inst.is_dir(), "missing {}", inst.display());
        assert_eq!(mode_of(&inst), 0o700, "{name} dir mode");
        for file in ["flags.json", "worker.log", "supervisor-state.json", ".lock"] {
            let path = inst.join(file);
            assert!(path.exists(), "missing {}", path.display());
            assert_eq!(mode_of(&path), 0o600, "{name}/{file} mode");
        }
        let socket = inst.join("control.sock");
        assert!(socket.exists(), "missing {}", socket.display());
        assert_eq!(mode_of(&socket), 0o600, "{name} socket mode");
        assert_eq!(mode_of(&inst.join("data")), 0o700, "{name} data dir mode");
        sockets.push(socket.clone());

        let flags: Value =
            serde_json::from_str(&std::fs::read_to_string(inst.join("flags.json")).unwrap())
                .unwrap();
        match *name {
            "alpha" => assert_eq!(flags["DFIntTaskSchedulerTargetFps"], "6"),
            "beta" => assert_eq!(flags["FFlagDebugDisableTelemetryV2Stat"], "True"),
            "gamma" => assert_eq!(flags, json!({})),
            _ => unreachable!(),
        }

        // Worker status via the public CLI JSON path.
        let status_json = cli_json(&["--root", &root_s, "status", name]);
        assert_eq!(status_json["status"], "status");
        assert_eq!(status_json["instance"]["name"], *name);
        assert_eq!(status_json["instance"]["state"], "running");
        let expected_profile = if *name == "alpha" {
            "pixel-7a"
        } else {
            "pixel-8"
        };
        assert_eq!(status_json["instance"]["device_profile"], expected_profile);
        let pid = status_json["instance"]["pid"].as_u64().unwrap() as u32;
        assert_eq!(status_json["worker"]["pid"].as_u64().unwrap() as u32, pid);
        assert_eq!(status_json["worker"]["mode"], "minimal");
        assert_eq!(status_json["worker"]["fps"], 5);
        assert_eq!(status_json["worker"]["state"], "idle");
        assert!(status_json["worker"]["place_id"].is_null());
        assert!(status_json["worker"]["uptime_ms"].as_u64().is_some());
        assert!(instances[idx].pid == Some(pid));
        assert!(!pids.contains(&pid), "worker pids must differ");
        pids.push(pid);

        // Env/proxy report: distinct roots/files/flags and no cross-instance
        // proxy leakage; gamma has no proxy so inherited parent proxies must
        // have been removed.
        let report: Value =
            serde_json::from_str(&std::fs::read_to_string(inst.join("env-report.json")).unwrap())
                .unwrap();
        assert_eq!(report["profile"], *name);
        if *name == "alpha" {
            assert_eq!(report["device_profile"], "pixel-7a");
        } else {
            assert!(report["device_profile"].is_null());
        }
        let canonical_inst = root_canon.join(name);
        assert_eq!(
            report["profile_root"].as_str().unwrap(),
            root_canon.to_str().unwrap()
        );
        assert_eq!(
            report["profile_dir"].as_str().unwrap(),
            canonical_inst.to_str().unwrap()
        );
        assert_eq!(
            report["files_dir"].as_str().unwrap(),
            canonical_inst.join("data").to_str().unwrap()
        );
        assert_eq!(
            report["flags_path"].as_str().unwrap(),
            canonical_inst.join("flags.json").to_str().unwrap()
        );
        assert_eq!(
            report["control_socket"].as_str().unwrap(),
            canonical_inst.join("control.sock").to_str().unwrap()
        );
        let vars = report["proxy_vars"].as_object().unwrap();
        for key in [
            "TONIC_PROXY",
            "ALL_PROXY",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "all_proxy",
            "http_proxy",
            "https_proxy",
        ] {
            let entry = vars
                .get(key)
                .unwrap_or_else(|| panic!("{name} missing {key}"));
            match *name {
                "alpha" => {
                    assert_eq!(entry["set"], true, "{key}");
                    assert_eq!(entry["host"], "proxy-a.example", "{key}");
                    assert_eq!(entry["has_credentials"], true, "{key}");
                }
                "beta" => {
                    assert_eq!(entry["set"], true, "{key}");
                    assert_eq!(entry["host"], "proxy-b.example", "{key}");
                    assert_eq!(entry["has_credentials"], true, "{key}");
                }
                _ => {
                    assert_eq!(entry["set"], false, "{key} leaked into gamma");
                    assert!(entry["host"].is_null(), "{key}");
                }
            }
        }
    }
    assert_ne!(sockets[0], sockets[1]);
    assert_ne!(sockets[1], sockets[2]);

    // Independent IPC Launch/Status per worker.
    let launch_alpha = cli_json(&["--root", &root_s, "launch", "alpha", "--place-id", "111"]);
    assert_eq!(launch_alpha["status"], "worker");
    assert_eq!(launch_alpha["response"]["status"], "ok");
    let launch_beta = cli_json(&["--root", &root_s, "launch", "beta", "--place-id", "222"]);
    assert_eq!(launch_beta["response"]["status"], "ok");
    let (_, alpha_worker) = instance_status(&run, "alpha");
    let (_, beta_worker) = instance_status(&run, "beta");
    let alpha_place = match alpha_worker.unwrap() {
        ControlResponse::Status {
            place_id, state, ..
        } => {
            assert_eq!(state, "in_game");
            place_id
        }
        other => panic!("unexpected alpha status {other:?}"),
    };
    let beta_place = match beta_worker.unwrap() {
        ControlResponse::Status {
            place_id, state, ..
        } => {
            assert_eq!(state, "in_game");
            place_id
        }
        other => panic!("unexpected beta status {other:?}"),
    };
    assert_eq!(alpha_place, Some(111));
    assert_eq!(beta_place, Some(222));
    assert!(matches!(
        direct_control(&sockets[0], &ControlRequest::Status),
        ControlResponse::Status {
            place_id: Some(111),
            ..
        }
    ));
    assert!(matches!(
        direct_control(&sockets[1], &ControlRequest::Status),
        ControlResponse::Status {
            place_id: Some(222),
            ..
        }
    ));

    // Malformed and oversized frames are rejected cleanly while the server
    // keeps serving valid requests. Check both worker and supervisor sockets.
    let mut malformed = 3u32.to_be_bytes().to_vec();
    malformed.extend_from_slice(b"bad");
    assert!(raw_error_response(&sockets[0], &malformed).contains("invalid JSON"));
    let oversized = ((MAX_FRAME_LEN as u32) + 1).to_be_bytes();
    assert!(raw_error_response(&sockets[0], &oversized).contains("exceeds"));
    assert!(matches!(
        direct_control(&sockets[0], &ControlRequest::Status),
        ControlResponse::Status { .. }
    ));
    assert!(raw_admin_error_response(&run.admin_socket, &malformed).contains("invalid JSON"));
    assert!(matches!(
        run.admin(&AdminRequest::List).unwrap(),
        AdminResponse::List { .. }
    ));

    // Duplicate profile name is rejected by flock while alpha holds its lock,
    // and manifest duplicate names are refused before spawning.
    let dup_socket = root.join("dup.sock");
    let dup_report = root.join("dup-report.json");
    let dup_output = Command::new(stub_bin())
        .env("TONIC_PROFILE_ROOT", &root)
        .arg("--profile")
        .arg("alpha")
        .arg("--control-socket")
        .arg(&dup_socket)
        .arg("--report")
        .arg(&dup_report)
        .output()
        .expect("spawn duplicate stub worker");
    assert_eq!(dup_output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&dup_output.stderr).contains("already in use"),
        "stderr: {}",
        String::from_utf8_lossy(&dup_output.stderr)
    );
    assert!(!dup_socket.exists());
    let dup_manifest = dir.path.join("dup-manifest.json");
    write_manifest(
        &dup_manifest,
        &json!({
            "worker": { "program": stub_bin().to_string_lossy() },
            "instances": [{ "name": "alpha" }, { "name": "alpha" }]
        }),
    );
    let dup_validate = cli(&[
        "--root",
        &root_s,
        "validate",
        "--config",
        dup_manifest.to_str().unwrap(),
    ]);
    assert_eq!(dup_validate.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&dup_validate.stderr).contains("duplicate instance name"),
        "stderr: {}",
        String::from_utf8_lossy(&dup_validate.stderr)
    );

    // Independent raw IPC Shutdown: alpha exits cleanly, beta stays up.
    let alpha_pid = pids[0];
    assert!(matches!(
        direct_control(&sockets[0], &ControlRequest::Shutdown),
        ControlResponse::Ok { .. }
    ));
    assert!(wait_until(Duration::from_secs(5), || {
        !sockets[0].exists() && pid_gone(alpha_pid)
    }));
    let (alpha_summary, _) = instance_status(&run, "alpha");
    assert_eq!(alpha_summary.state, "stopped");
    assert!(alpha_summary.pid.is_none());
    let (beta_summary, beta_worker) = instance_status(&run, "beta");
    assert_eq!(beta_summary.state, "running");
    assert!(beta_summary.pid.is_some());
    assert!(matches!(beta_worker, Some(ControlResponse::Status { .. })));

    // Explicit CLI Shutdown of gamma (configured `always`) must not respawn.
    let gamma_pid = pids[2];
    let gamma_shutdown = cli_json(&["--root", &root_s, "shutdown", "gamma"]);
    assert_eq!(gamma_shutdown["status"], "ok");
    assert!(wait_until(Duration::from_secs(5), || {
        let (summary, _) = instance_status(&run, "gamma");
        summary.state == "stopped" && pid_gone(gamma_pid)
    }));
    std::thread::sleep(Duration::from_millis(150));
    let (gamma_summary, _) = instance_status(&run, "gamma");
    assert_eq!(gamma_summary.state, "stopped");
    assert!(gamma_summary.pid.is_none());
    assert_eq!(gamma_summary.restarts, 0);
    assert!(!sockets[2].exists());

    // Worker logs captured stdout with credentials redacted; host stays
    // visible and no proxy secret appears in any log or status output.
    for (name, host, secret) in [
        ("alpha", "proxy-a.example", "secret-alpha"),
        ("beta", "proxy-b.example", "secret-beta"),
    ] {
        let log = std::fs::read_to_string(root.join(name).join("worker.log")).unwrap();
        assert!(
            log.contains(&format!("proxy_host={host}")),
            "{name} log: {log}"
        );
        assert!(log.contains("proxy_url=[REDACTED]"), "{name} log: {log}");
        assert!(!log.contains(secret), "{name} leaked {secret}: {log}");
        assert!(
            !log.contains("user-a") && !log.contains("user-b"),
            "{name} leaked userinfo: {log}"
        );
        let status_json =
            serde_json::to_string(&cli_json(&["--root", &root_s, "status", name])).unwrap();
        assert!(!status_json.contains(secret));
        assert!(!status_json.contains(host));
    }
    let gamma_log = std::fs::read_to_string(root.join("gamma").join("worker.log")).unwrap();
    assert!(!gamma_log.contains("leaksecret"));
    assert!(!gamma_log.contains("leak.example"));
    let supervisor_out = run.stdout();
    let supervisor_err = run.stderr();
    for secret in [
        "secret-alpha",
        "secret-beta",
        "cookie-super-secret",
        "wg-private-secret",
        "leaksecret",
    ] {
        assert!(!supervisor_out.contains(secret), "stdout leaked {secret}");
        assert!(!supervisor_err.contains(secret), "stderr leaked {secret}");
    }

    // Stop all: CLI waits for socket cleanup, supervisor exits 0, and every
    // worker process is gone (no orphan children).
    let beta_pid = beta_summary.pid.unwrap();
    let stop_out = cli(&["--root", &root_s, "--json", "stop"]);
    assert!(
        stop_out.status.success(),
        "stop failed: {}",
        String::from_utf8_lossy(&stop_out.stderr)
    );
    let stop_json: Value = serde_json::from_slice(&stop_out.stdout).unwrap();
    assert_eq!(stop_json["status"], "ok");
    let mut run = run;
    let exit = run.wait_exit(Duration::from_secs(8));
    assert_eq!(exit.code(), Some(0));
    assert!(!run.admin_socket.exists(), "admin socket not unlinked");
    assert!(wait_until(Duration::from_secs(5), || {
        pid_gone(beta_pid) && pid_gone(gamma_pid)
    }));
}

#[test]
fn restart_policies_backoff_retry_caps_and_terminal_states() {
    let dir = TestDir::new("restart");
    let root = dir.path.join("root");
    let manifest_path = dir.path.join("manifest.json");
    write_manifest(
        &manifest_path,
        &json!({
            "worker": { "program": stub_bin().to_string_lossy() },
            "instances": [
                {
                    "name": "never_fail",
                    "args": ["--exit-after-ms", "20", "--exit-code", "1"],
                    "restart": "never",
                    "max_retries": 3,
                    "backoff_ms": 20,
                    "max_backoff_ms": 50
                },
                {
                    "name": "onfail_ok",
                    "args": ["--exit-after-ms", "20", "--exit-code", "0"],
                    "restart": "on-failure",
                    "max_retries": 3,
                    "backoff_ms": 20,
                    "max_backoff_ms": 50
                },
                {
                    "name": "onfail_retry",
                    "args": ["--exit-after-ms", "20", "--exit-code", "1"],
                    "restart": "on-failure",
                    "max_retries": 3,
                    "backoff_ms": 20,
                    "max_backoff_ms": 50
                },
                {
                    "name": "always_retry",
                    "args": ["--exit-after-ms", "20", "--exit-code", "0"],
                    "restart": "always",
                    "max_retries": 1,
                    "backoff_ms": 20,
                    "max_backoff_ms": 50
                }
            ]
        }),
    );
    let run = SupervisorRun::start(&dir, &root, &manifest_path, &[], 1000);
    let terminal = wait_until(Duration::from_secs(8), || {
        let Ok(AdminResponse::List { instances }) = run.admin(&AdminRequest::List) else {
            return false;
        };
        let get = |name: &str| instances.iter().find(|i| i.name == name).unwrap();
        get("never_fail").state == "failed"
            && get("never_fail").restarts == 0
            && get("never_fail").last_exit_code == Some(1)
            && get("onfail_ok").state == "stopped"
            && get("onfail_ok").restarts == 0
            && get("onfail_ok").last_exit_code == Some(0)
            && get("onfail_retry").state == "failed"
            && get("onfail_retry").restarts == 3
            && get("onfail_retry").last_exit_code == Some(1)
            && get("always_retry").state == "failed"
            && get("always_retry").restarts == 1
            && get("always_retry").last_exit_code == Some(0)
            && instances.iter().all(|i| i.pid.is_none())
    });
    assert!(
        terminal,
        "restart states not reached: {:?}\nlogs:\n{}",
        list_instances(&run),
        std::fs::read_to_string(root.join("onfail_retry/worker.log")).unwrap_or_default()
    );

    let log = |name: &str| {
        std::fs::read_to_string(root.join(name).join("worker.log")).unwrap_or_default()
    };
    let starts = |name: &str| log(name).matches("started run=").count();
    assert_eq!(starts("never_fail"), 1);
    assert_eq!(starts("onfail_ok"), 1);
    assert_eq!(starts("onfail_retry"), 4, "initial + max_retries(3)");
    assert_eq!(starts("always_retry"), 2, "initial + max_retries(1)");
    let retry_log = log("onfail_retry");
    for delay in ["delay_ms=20", "delay_ms=40", "delay_ms=50"] {
        assert!(retry_log.contains(delay), "missing {delay} in {retry_log}");
    }
    assert!(log("always_retry").contains("delay_ms=20"));
    assert!(!log("never_fail").contains("restart attempt"));
    assert!(!log("onfail_ok").contains("restart attempt"));

    let status = run.stop_all();
    assert_eq!(status.code(), Some(0));
}

#[test]
fn screenshot_command_returns_owner_only_png_and_refuses_minimal() {
    let dir = TestDir::new("screenshot");
    let root = dir.path.join("root");
    let root_canon = std::fs::canonicalize(&dir.path).unwrap().join("root");
    let root_s = root.to_str().unwrap().to_string();
    let manifest_path = dir.path.join("manifest.json");
    write_manifest(
        &manifest_path,
        &json!({
            "worker": { "program": stub_bin().to_string_lossy() },
            "instances": [{
                "name": "shot",
                "args": ["--mode", "cpu-render"],
                "restart": "never"
            }]
        }),
    );
    let run = SupervisorRun::start(&dir, &root, &manifest_path, &[], 1000);
    run.wait_for_running(&["shot"], Duration::from_secs(8));

    let shot = cli_json(&["--root", &root_s, "screenshot", "shot"]);
    assert_eq!(shot["status"], "worker");
    assert_eq!(shot["response"]["status"], "screenshot");
    assert_eq!(shot["response"]["width"], 8);
    assert_eq!(shot["response"]["height"], 6);
    let path_text = shot["response"]["path"].as_str().unwrap();
    let path = PathBuf::from(path_text);
    assert!(
        path.starts_with(root_canon.join("shot").join("screenshots")),
        "screenshot path escaped profile: {path_text}"
    );
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(
        shot["response"]["bytes"].as_u64().unwrap(),
        bytes.len() as u64
    );
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert_eq!(mode_of(&path), 0o600);
    assert_eq!(mode_of(path.parent().unwrap()), 0o700);

    // The root passed to the stub is the supervisor's resolved root.
    let control_socket = std::fs::canonicalize(&root)
        .unwrap()
        .join("shot/control.sock");
    assert!(matches!(
        direct_control(
            &control_socket,
            &ControlRequest::SetMode {
                mode: GraphicsMode::Minimal
            }
        ),
        ControlResponse::Ok {
            mode: GraphicsMode::Minimal,
            ..
        }
    ));
    let refused = cli(&["--root", &root_s, "--json", "screenshot", "shot"]);
    assert_eq!(refused.status.code(), Some(1));
    let refused_json: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(refused_json["status"], "worker");
    assert_eq!(refused_json["response"]["status"], "error");
    assert!(
        refused_json["response"]["message"]
            .as_str()
            .unwrap()
            .contains("cpu-render"),
        "{refused_json}"
    );
    let status = run.stop_all();
    assert_eq!(status.code(), Some(0));
}

#[test]
fn sigterm_clean_stop_propagates_and_overrides_always_without_orphans() {
    let dir = TestDir::new("sigterm");
    let root = dir.path.join("root");
    let manifest_path = dir.path.join("manifest.json");
    write_manifest(
        &manifest_path,
        &json!({
            "worker": { "program": stub_bin().to_string_lossy() },
            "instances": [
                {
                    "name": "always_ipc",
                    "restart": "always",
                    "max_retries": 5,
                    "backoff_ms": 20,
                    "max_backoff_ms": 100
                },
                {
                    "name": "always_sigterm",
                    "args": ["--no-control"],
                    "restart": "always",
                    "max_retries": 5,
                    "backoff_ms": 20,
                    "max_backoff_ms": 100
                }
            ]
        }),
    );
    let mut run = SupervisorRun::start(&dir, &root, &manifest_path, &[], 1000);
    let instances = run.wait_for_running(&["always_ipc"], Duration::from_secs(8));
    let ipc_pid = instances
        .iter()
        .find(|i| i.name == "always_ipc")
        .unwrap()
        .pid
        .unwrap();
    // The second instance has no control socket, so wait for it separately.
    assert!(wait_until(Duration::from_secs(5), || {
        list_instances(&run)
            .iter()
            .find(|i| i.name == "always_sigterm")
            .is_some_and(|i| i.state == "running" && i.pid.is_some())
    }));
    let sigterm_pid = list_instances(&run)
        .iter()
        .find(|i| i.name == "always_sigterm")
        .unwrap()
        .pid
        .unwrap();

    run.signal(Signal::SIGTERM);
    let status = run.wait_exit(Duration::from_secs(8));
    assert_eq!(status.code(), Some(0), "stderr: {}", run.stderr());
    assert_eq!(status.signal(), None);
    assert!(!run.admin_socket.exists());
    assert!(wait_until(Duration::from_secs(5), || {
        pid_gone(ipc_pid) && pid_gone(sigterm_pid)
    }));
    let ipc_log = std::fs::read_to_string(root.join("always_ipc/worker.log")).unwrap();
    let sigterm_log = std::fs::read_to_string(root.join("always_sigterm/worker.log")).unwrap();
    assert_eq!(ipc_log.matches("started run=").count(), 1, "{ipc_log}");
    assert_eq!(
        sigterm_log.matches("started run=").count(),
        1,
        "{sigterm_log}"
    );
    assert!(
        ipc_log.contains("shutdown requested via control socket"),
        "{ipc_log}"
    );
    assert!(sigterm_log.contains("sent SIGTERM"), "{sigterm_log}");
}

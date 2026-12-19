//! Command-line interface for the multi-instance supervisor.
//!
//! One binary provides both the foreground supervisor (`run`) and the client
//! commands (`list`, `status`, `launch`, `leave`, `shutdown`, `stop`). Client
//! commands talk to the running supervisor over its owner-only admin Unix
//! socket using [`tonic_core::ipc`] framing. See [`USAGE`] for the manifest
//! schema and the honest proxy/egress note.

use crate::config::{admin_socket_path, load_manifest, resolve_root, InstancePaths};
use crate::process::{Supervisor, SupervisorOptions};
use crate::protocol::{send_admin, AdminRequest, AdminResponse};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tonic_core::ipc::{ControlResponse, GraphicsMode};

pub const USAGE: &str = "\
usage:
  tonic-supervisor [--root <dir>] [--socket <path>] [--json] <command> [options]

commands:
  run --config <manifest.json> [--root <dir>] [--netns <name>] [--stop-timeout-ms <ms>]
      Spawn all configured instances and supervise them in the foreground.
      SIGINT/SIGTERM cleanly stops all workers (IPC Shutdown then SIGTERM
      fallback, SIGKILL after the timeout) and reaps them before exiting.
  validate --config <manifest.json> [--root <dir>] [--json]
      Validate a manifest and print the isolated instance layout without
      spawning anything.
  list [--root <dir>] [--socket <path>] [--json]
      List instance supervisor state through a running supervisor.
  status <name> [--root <dir>] [--socket <path>] [--json]
      Show supervisor state plus the worker's IPC Status (pid, mode, fps,
      state, place_id, uptime_ms, rss_kib, peak_rss_kib).
  launch <name> --place-id <id> [--job-id <id>] [--root <dir>] [--socket <path>] [--json]
      Send ControlRequest::Launch to one worker (place-id launches only).
  leave <name> [--root <dir>] [--socket <path>] [--json]
      Send ControlRequest::Leave to one worker.
  screenshot <name> [--root <dir>] [--socket <path>] [--json]
      Ask one cpu-render worker to save an owner-only PNG under
      <profile>/screenshots/ and return its path, dimensions and byte count.
  shutdown <name> [--root <dir>] [--socket <path>] [--json]
      Ask one worker to shut down over IPC and mark it stopped so `always`
      does not respawn it.
  stop [--root <dir>] [--socket <path>] [--json]
      Stop every worker and the supervisor, waiting for socket cleanup.

manifest (JSON) fields:
  root: optional instance root directory (CLI --root overrides)
  worker: { \"program\": \"tonic-runtime\", \"args\": [...] }
  instances: [{
    \"name\": \"alpha\",            // letters, digits, - or _ only (1..=64)
    \"args\": [...],               // extra worker args
    \"proxy\": \"socks5://...\",    // optional per-instance proxy env
    \"netns\": \"tonic-alpha\",     // optional ip netns exec <name>
    \"restart\": \"never\" | \"on-failure\" | \"always\",
    \"max_retries\": 3,            // optional cap; omitted = unlimited
    \"backoff_ms\": 250,           // bounded exponential backoff start
    \"max_backoff_ms\": 10000,     // backoff cap
    \"flags\": { \"DFIntTaskSchedulerTargetFps\": \"5\" },
    \"cookie_env\": \"ROBLOX_COOKIE\",
    \"device_profile\": \"pixel-8\" // optional: pixel-8 | pixel-7a | galaxy-s23 | galaxy-tab-s9 | oneplus-11
  }]

isolation:
  Each instance gets <root>/<name>/ as its profile directory
  (TONIC_PROFILE_ROOT=<root>, --profile <name>), with its own TONIC_FILES_DIR
  (<dir>/data), flags.json, worker.log, control.sock, and runtime .lock.
  Workers are always launched with --profile <name>
  --control-socket <root>/<name>/control.sock. Duplicate names and path-like
  names are rejected.

proxy / egress (important):
  --proxy sets TONIC_PROXY plus ALL_PROXY, HTTP_PROXY, HTTPS_PROXY and the
  lowercase variants for that child only; children without a proxy have all
  seven variables removed. TONIC_PROXY only covers Rust ureq HTTP fetches
  (APK fetch, client settings, identity lookup). libroblox.so's C++ TCP and
  RakNet UDP game traffic does NOT honour those variables; it requires OS
  routing such as --netns <name> (ip netns exec), WireGuard, or an external
  transparent proxy. `--netns` is passed to `ip netns exec <name>` for every
  instance and requires the namespace to exist and appropriate privileges.
  Cookie env values, proxy credentials, and WG keys are never printed in
  supervisor logs/status and are redacted from captured worker logs.
";

pub fn run(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("error: {err}\n");
            eprint!("{USAGE}");
            2
        }
    }
}

#[derive(Default)]
struct Parsed {
    command: Option<String>,
    positionals: Vec<String>,
    root: Option<PathBuf>,
    socket: Option<PathBuf>,
    config: Option<PathBuf>,
    netns: Option<String>,
    stop_timeout_ms: Option<u64>,
    place_id: Option<u64>,
    job_id: Option<String>,
    json: bool,
    help: bool,
}

fn take_value(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn parse(args: &[String]) -> Result<Parsed, String> {
    let mut parsed = Parsed::default();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                parsed.help = true;
                i += 1;
            }
            "--json" => {
                parsed.json = true;
                i += 1;
            }
            "--root" => {
                let value = take_value(args, &mut i, "--root")?;
                if value.is_empty() {
                    return Err("--root needs a path".into());
                }
                parsed.root = Some(PathBuf::from(value));
                i += 1;
            }
            "--socket" => {
                let value = take_value(args, &mut i, "--socket")?;
                if value.is_empty() {
                    return Err("--socket needs a path".into());
                }
                parsed.socket = Some(PathBuf::from(value));
                i += 1;
            }
            "--config" => {
                let value = take_value(args, &mut i, "--config")?;
                if value.is_empty() {
                    return Err("--config needs a path".into());
                }
                parsed.config = Some(PathBuf::from(value));
                i += 1;
            }
            "--netns" => {
                let value = take_value(args, &mut i, "--netns")?;
                crate::config::validate_netns(&value)?;
                parsed.netns = Some(value);
                i += 1;
            }
            "--stop-timeout-ms" => {
                let value = take_value(args, &mut i, "--stop-timeout-ms")?;
                let ms: u64 = value
                    .parse()
                    .map_err(|_| "--stop-timeout-ms wants a whole number".to_string())?;
                if ms == 0 {
                    return Err("--stop-timeout-ms must be at least 1".into());
                }
                parsed.stop_timeout_ms = Some(ms);
                i += 1;
            }
            "--place-id" => {
                let value = take_value(args, &mut i, "--place-id")?;
                parsed.place_id = Some(
                    value
                        .parse()
                        .map_err(|_| "--place-id wants a whole number".to_string())?,
                );
                i += 1;
            }
            "--job-id" => {
                let value = take_value(args, &mut i, "--job-id")?;
                if value.is_empty() {
                    return Err("--job-id needs a value".into());
                }
                parsed.job_id = Some(value);
                i += 1;
            }
            arg if arg.starts_with('-') => {
                return Err(format!("unrecognised option: {arg}"));
            }
            arg => {
                if parsed.command.is_none() {
                    parsed.command = Some(arg.to_string());
                } else {
                    parsed.positionals.push(arg.to_string());
                }
                i += 1;
            }
        }
    }
    Ok(parsed)
}

fn dispatch(args: &[String]) -> Result<i32, String> {
    let parsed = parse(args)?;
    if parsed.help {
        print!("{USAGE}");
        return Ok(0);
    }
    let Some(command) = parsed.command.as_deref() else {
        return Err("missing command".into());
    };
    match command {
        "run" => cmd_run(parsed),
        "validate" => cmd_validate(parsed),
        "list" => cmd_list(parsed),
        "status" => cmd_status(parsed),
        "launch" => cmd_launch(parsed),
        "leave" => cmd_leave(parsed),
        "screenshot" => cmd_screenshot(parsed),
        "shutdown" => cmd_shutdown(parsed),
        "stop" => cmd_stop(parsed),
        other => Err(format!("unknown command {other:?}")),
    }
}

fn require_config(parsed: &Parsed) -> Result<PathBuf, String> {
    parsed
        .config
        .clone()
        .ok_or_else(|| "missing --config <manifest.json>".into())
}

fn require_no_positionals(parsed: &Parsed) -> Result<(), String> {
    if !parsed.positionals.is_empty() {
        return Err(format!(
            "unexpected argument(s): {}",
            parsed.positionals.join(" ")
        ));
    }
    Ok(())
}

fn require_one_name(parsed: &Parsed) -> Result<String, String> {
    if parsed.positionals.len() != 1 {
        return Err("expected exactly one instance name".into());
    }
    Ok(parsed.positionals[0].clone())
}

fn cmd_run(parsed: Parsed) -> Result<i32, String> {
    require_no_positionals(&parsed)?;
    let config_path = require_config(&parsed)?;
    let manifest = load_manifest(&config_path)?;
    let root = resolve_root(&manifest, &config_path, parsed.root.as_deref())?;
    let options = SupervisorOptions {
        netns_override: parsed.netns,
        stop_timeout: Duration::from_millis(parsed.stop_timeout_ms.unwrap_or(5000)),
    };
    let supervisor = Supervisor::new(&manifest, &root, options)?;
    let stop = Arc::new(AtomicBool::new(false));
    let handler_stop = Arc::clone(&stop);
    ctrlc::set_handler(move || {
        handler_stop.store(true, Ordering::SeqCst);
    })
    .map_err(|e| format!("could not install SIGINT/SIGTERM handler: {e}"))?;
    supervisor.run(stop)?;
    Ok(0)
}

fn cmd_validate(parsed: Parsed) -> Result<i32, String> {
    require_no_positionals(&parsed)?;
    let config_path = require_config(&parsed)?;
    let manifest = load_manifest(&config_path)?;
    let root = resolve_root(&manifest, &config_path, parsed.root.as_deref())?;
    let mut names = Vec::new();
    for instance in &manifest.instances {
        let paths = InstancePaths::resolve(&root, &instance.name)?;
        if parsed.json {
            names.push(instance.name.clone());
        } else {
            println!(
                "{}: profile={} device_profile={} data={} flags={} log={} control={} lock={}",
                instance.name,
                paths.dir.display(),
                instance
                    .device_profile
                    .as_deref()
                    .unwrap_or(tonic_core::device_profile::DEFAULT_ID),
                paths.data_dir.display(),
                paths.flags_path.display(),
                paths.log_path.display(),
                paths.control_socket.display(),
                paths.lock_path.display()
            );
        }
    }
    if parsed.json {
        let value = serde_json::json!({
            "root": root.display().to_string(),
            "instances": names,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "valid: {} instance(s) under {}",
            manifest.instances.len(),
            root.display()
        );
    }
    Ok(0)
}

fn client_socket(parsed: &Parsed) -> Result<PathBuf, String> {
    if let Some(socket) = &parsed.socket {
        return Ok(socket.clone());
    }
    let Some(root) = &parsed.root else {
        return Err("pass --root <dir> or --socket <path>".into());
    };
    Ok(admin_socket_path(root))
}

fn cmd_list(parsed: Parsed) -> Result<i32, String> {
    require_no_positionals(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::List)?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_status(parsed: Parsed) -> Result<i32, String> {
    let name = require_one_name(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::Status { name })?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_launch(parsed: Parsed) -> Result<i32, String> {
    let name = require_one_name(&parsed)?;
    let place_id = parsed
        .place_id
        .ok_or_else(|| "launch needs --place-id <id>".to_string())?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(
        &socket,
        &AdminRequest::Launch {
            name,
            place_id,
            job_id: parsed.job_id,
        },
    )?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_leave(parsed: Parsed) -> Result<i32, String> {
    let name = require_one_name(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::Leave { name })?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_screenshot(parsed: Parsed) -> Result<i32, String> {
    let name = require_one_name(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::Screenshot { name })?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_shutdown(parsed: Parsed) -> Result<i32, String> {
    let name = require_one_name(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::Shutdown { name })?;
    Ok(print_response(&response, parsed.json))
}

fn cmd_stop(parsed: Parsed) -> Result<i32, String> {
    require_no_positionals(&parsed)?;
    let socket = client_socket(&parsed)?;
    let response = send_admin(&socket, &AdminRequest::StopAll)?;
    let code = print_response(&response, parsed.json);
    if code != 0 {
        return Ok(code);
    }
    let wait_ms = parsed.stop_timeout_ms.unwrap_or(5000) + 5000;
    let deadline = Instant::now() + Duration::from_millis(wait_ms);
    while socket.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if socket.exists() {
        return Err(format!(
            "supervisor socket {} still exists after stop",
            socket.display()
        ));
    }
    Ok(0)
}

fn control_response_code(response: &ControlResponse) -> i32 {
    match response {
        ControlResponse::Error { .. } => 1,
        _ => 0,
    }
}

fn mode_label(mode: GraphicsMode) -> &'static str {
    match mode {
        GraphicsMode::Minimal => "minimal",
        GraphicsMode::CpuRender => "cpu-render",
    }
}

fn print_control_response(response: &ControlResponse) -> i32 {
    match response {
        ControlResponse::Ok { mode, pid } => {
            println!("ok mode={} pid={pid}", mode_label(*mode));
            0
        }
        ControlResponse::Status {
            pid,
            mode,
            fps,
            state,
            place_id,
            uptime_ms,
            rss_kib,
            peak_rss_kib,
        } => {
            println!(
                "worker pid={pid} mode={} fps={fps} state={state} place_id={} uptime_ms={uptime_ms} rss_kib={} peak_rss_kib={}",
                mode_label(*mode),
                place_id.map_or_else(|| "none".into(), |p| p.to_string()),
                rss_kib.map_or_else(|| "n/a".into(), |r| r.to_string()),
                peak_rss_kib.map_or_else(|| "n/a".into(), |r| r.to_string())
            );
            0
        }
        ControlResponse::Screenshot {
            path,
            width,
            height,
            bytes,
        } => {
            println!("screenshot path={path} width={width} height={height} bytes={bytes}");
            0
        }
        ControlResponse::Error { message } => {
            eprintln!("worker error: {message}");
            1
        }
    }
}

fn print_response(response: &AdminResponse, json: bool) -> i32 {
    if json {
        let text = serde_json::to_string_pretty(response)
            .unwrap_or_else(|e| format!("{{\"status\":\"error\",\"message\":\"{e}\"}}"));
        println!("{text}");
        return match response {
            AdminResponse::Error { .. } => 1,
            AdminResponse::Worker { response } => control_response_code(response),
            AdminResponse::Ok {
                worker: Some(worker),
                ..
            } => control_response_code(worker),
            _ => 0,
        };
    }
    match response {
        AdminResponse::List { instances } => {
            if instances.is_empty() {
                println!("no instances");
            }
            for inst in instances {
                println!(
                    "{}\tstate={}\tpid={}\trestarts={}\tpolicy={}\tmax_retries={}\tdesired={}\tproxy_configured={}\tdevice_profile={}\tnetns={}\tlast_exit_code={}\tlast_exit_signal={}",
                    inst.name,
                    inst.state,
                    inst.pid.map_or_else(|| "-".into(), |p| p.to_string()),
                    inst.restarts,
                    inst.restart_policy.label(),
                    inst.max_retries
                        .map_or_else(|| "unlimited".into(), |m| m.to_string()),
                    inst.desired_running,
                    inst.proxy_configured,
                    inst.device_profile,
                    inst.netns.as_deref().unwrap_or("-"),
                    inst.last_exit_code
                        .map_or_else(|| "-".into(), |c| c.to_string()),
                    inst.last_exit_signal
                        .map_or_else(|| "-".into(), |s| s.to_string()),
                );
            }
            0
        }
        AdminResponse::Status { instance, worker } => {
            println!(
                "{} state={} pid={} restarts={} policy={} device_profile={}",
                instance.name,
                instance.state,
                instance.pid.map_or_else(|| "-".into(), |p| p.to_string()),
                instance.restarts,
                instance.restart_policy.label(),
                instance.device_profile
            );
            match worker {
                Some(worker) => print_control_response(worker),
                None => {
                    println!("worker unavailable (no active control socket response)");
                    0
                }
            }
        }
        AdminResponse::Worker { response } => print_control_response(response),
        AdminResponse::Ok { message, worker } => {
            println!("{message}");
            match worker {
                Some(worker) => print_control_response(worker),
                None => 0,
            }
        }
        AdminResponse::Error { message } => {
            eprintln!("error: {message}");
            1
        }
    }
}

/// Wrapper allowing tests and `main` to locate the admin socket for a root.
pub fn socket_for_root(root: &Path) -> PathBuf {
    admin_socket_path(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_commands_options_and_help() {
        let parsed = parse(&args(&[
            "--root",
            "/tmp/root",
            "--json",
            "launch",
            "alpha",
            "--place-id",
            "1818",
            "--job-id",
            "srv",
        ]))
        .unwrap();
        assert_eq!(parsed.command.as_deref(), Some("launch"));
        assert_eq!(parsed.positionals, vec!["alpha"]);
        assert_eq!(parsed.place_id, Some(1818));
        assert_eq!(parsed.job_id.as_deref(), Some("srv"));
        assert!(parsed.json);
        assert_eq!(parsed.root, Some(PathBuf::from("/tmp/root")));

        let parsed = parse(&args(&["--help"])).unwrap();
        assert!(parsed.help);
    }

    #[test]
    fn refuses_unknown_options_bad_values_and_missing_arguments() {
        for bad in [
            vec!["--bogus", "list"],
            vec!["--place-id", "soon", "launch", "a"],
            vec!["--stop-timeout-ms", "0", "run"],
            vec!["--netns", "../escape", "run"],
            vec!["--socket", "", "list"],
        ] {
            assert!(parse(&args(&bad)).is_err(), "{bad:?}");
        }
        assert!(dispatch(&args(&["status"])).is_err());
        assert!(dispatch(&args(&["list"])).is_err());
        assert!(dispatch(&args(&["launch", "a"])).is_err());
        assert!(dispatch(&args(&["run"])).is_err());
        assert!(dispatch(&args(&["validate", "extra"])).is_err());
        assert!(dispatch(&args(&["nope"])).is_err());
    }

    #[test]
    fn usage_documents_proxy_limitation_and_controls() {
        for needle in [
            "TONIC_PROXY only covers Rust ureq HTTP fetches",
            "libroblox.so",
            "ip netns exec",
            "--control-socket",
            "never",
            "on-failure",
            "always",
            "screenshot",
            "device_profile",
            "pixel-8",
        ] {
            assert!(USAGE.contains(needle), "usage missing {needle:?}");
        }
        assert_eq!(
            socket_for_root(Path::new("/x")),
            PathBuf::from("/x/supervisor.sock")
        );
    }
}

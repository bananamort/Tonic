//! Command-line entry point for the headless worker.
//!
//! No arguments (and `--smoke`) keep the Phase 0/1A/1B offline smoke check
//! that CI runs. `fetch-apk` downloads, pins and extracts an APK. Any other
//! invocation is engine boot with the flags below.

use crate::deeplink::JoinUrl;
use crate::sha256::Sha256Hash;
use tonic_core::ipc::GraphicsMode;

pub const USAGE: &str = "\
usage:
  tonic-runtime [--smoke]
  tonic-runtime fetch-apk [--apk-url <https-url>] [--sha256 <sha256:hex>] [--dest <dir>]
  tonic-runtime --lib-dir <dir> [engine options]

engine options:
  --apk <path>                 APK to serve assets from (extracted to cache)
  --lib-dir <dir>              directory holding the extracted libroblox.so
  --profile <name>             profile directory name (default: default)
  --join-url <url>             roblox:// or roblox-player:// link to deliver
  --cookie-env <VAR>           environment variable holding .ROBLOSECURITY
  --graphics-mode <mode>       minimal | cpu-render (default: minimal)
  --fps <N>                    target FPS override (default: 5)
  --run <secs>                 seconds to pump ALooper after handover (default: 15)
  --host-libc                  resolve libc from the host (diagnostic only)
  --report-unimplemented       print stub and unimplemented-gap reports on exit
";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchApkOptions {
    pub apk_url: Option<String>,
    pub sha256: Option<Sha256Hash>,
    pub dest: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
    pub apk: Option<std::path::PathBuf>,
    pub lib_dir: std::path::PathBuf,
    pub profile: String,
    pub join_url: Option<JoinUrl>,
    pub cookie_env: Option<String>,
    pub graphics_mode: GraphicsMode,
    pub fps: u16,
    pub run_seconds: u64,
    pub host_libc: bool,
    pub report_unimplemented: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Smoke,
    FetchApk(FetchApkOptions),
    Engine(EngineOptions),
    Help,
}

fn value(
    args: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
    flag: &str,
) -> Result<String, String> {
    args.next().ok_or_else(|| format!("{flag} needs a value"))
}

pub fn parse_args(args: &[String]) -> Result<Command, String> {
    let mut iter = args.to_vec().into_iter().peekable();
    let Some(first) = iter.next() else {
        return Ok(Command::Smoke);
    };
    match first.as_str() {
        "--smoke" => {
            if iter.next().is_some() {
                return Err("--smoke takes no arguments".into());
            }
            Ok(Command::Smoke)
        }
        "-h" | "--help" => Ok(Command::Help),
        "fetch-apk" => parse_fetch(&mut iter),
        _ => parse_engine(first, &mut iter),
    }
}

fn parse_fetch(
    iter: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
) -> Result<Command, String> {
    let mut opt = FetchApkOptions {
        apk_url: None,
        sha256: None,
        dest: None,
    };
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--apk-url" => opt.apk_url = Some(value(iter, "--apk-url")?),
            "--sha256" => {
                let raw = value(iter, "--sha256")?;
                opt.sha256 = Some(Sha256Hash::parse(&raw)?);
            }
            "--dest" => opt.dest = Some(std::path::PathBuf::from(value(iter, "--dest")?)),
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("unrecognised fetch-apk argument: {other}")),
        }
    }
    Ok(Command::FetchApk(opt))
}

fn parse_engine(
    first: String,
    iter: &mut std::iter::Peekable<std::vec::IntoIter<String>>,
) -> Result<Command, String> {
    let mut apk = None;
    let mut lib_dir = None;
    let mut profile = crate::profile::DEFAULT_NAME.to_string();
    let mut join_url = None;
    let mut cookie_env = None;
    let mut graphics_mode = GraphicsMode::Minimal;
    let mut fps = 5u16;
    let mut run_seconds = 15u64;
    let mut host_libc = false;
    let mut report_unimplemented = false;

    let mut pending: Option<String> = Some(first);
    loop {
        let arg = match pending.take() {
            Some(a) => a,
            None => match iter.next() {
                Some(a) => a,
                None => break,
            },
        };
        match arg.as_str() {
            "--apk" => apk = Some(std::path::PathBuf::from(value(iter, "--apk")?)),
            "--lib-dir" => lib_dir = Some(std::path::PathBuf::from(value(iter, "--lib-dir")?)),
            "--profile" => {
                let name = value(iter, "--profile")?;
                if !crate::profile::is_valid_name(&name) {
                    return Err(format!("--profile {name:?} is not a valid profile name"));
                }
                profile = name;
            }
            "--join-url" => {
                let raw = value(iter, "--join-url")?;
                join_url = Some(crate::deeplink::validate(&raw)?);
            }
            "--cookie-env" => {
                let var = value(iter, "--cookie-env")?;
                if var.is_empty() || var.contains('=') {
                    return Err("--cookie-env needs an environment variable name".into());
                }
                cookie_env = Some(var);
            }
            "--graphics-mode" => {
                let raw = value(iter, "--graphics-mode")?;
                graphics_mode = crate::graphics::parse_mode(&raw).ok_or_else(|| {
                    format!(
                        "--graphics-mode {raw:?} is not a graphics mode; known: minimal, cpu-render"
                    )
                })?;
            }
            "--fps" => {
                let raw = value(iter, "--fps")?;
                let n: u16 = raw
                    .parse()
                    .map_err(|_| "--fps wants a whole number".to_string())?;
                if n == 0 || n > 240 {
                    return Err("--fps must be between 1 and 240".into());
                }
                fps = n;
            }
            "--run" => {
                let raw = value(iter, "--run")?;
                run_seconds = raw
                    .parse()
                    .map_err(|_| "--run wants a number of seconds".to_string())?;
            }
            "--host-libc" => host_libc = true,
            "--report-unimplemented" => report_unimplemented = true,
            "-h" | "--help" => return Ok(Command::Help),
            other => return Err(format!("unrecognised argument: {other}")),
        }
    }
    let lib_dir = lib_dir.ok_or("--lib-dir is required")?;
    Ok(Command::Engine(EngineOptions {
        apk,
        lib_dir,
        profile,
        join_url,
        cookie_env,
        graphics_mode,
        fps,
        run_seconds,
        host_libc,
        report_unimplemented,
    }))
}

/// Run a command from already-collected arguments.
pub fn run(args: &[String]) -> i32 {
    match parse_args(args) {
        Ok(Command::Help) => {
            print!("{USAGE}");
            0
        }
        Ok(Command::Smoke) => {
            if let Err(err) = crate::bootstrap_smoke() {
                eprintln!("tonic-runtime bootstrap failed: {err}");
                return 1;
            }
            println!("tonic-runtime: phase-0 baseline ok");
            println!("tonic-runtime: phase-1a headless baseline ok");
            println!("tonic-runtime: phase-1b symbol routing + android framework baseline ok");
            0
        }
        Ok(Command::FetchApk(opt)) => match crate::engine::fetch_apk(&opt) {
            Ok(()) => 0,
            Err(err) => {
                eprintln!("fetch-apk failed: {err}");
                1
            }
        },
        Ok(Command::Engine(opt)) => crate::engine::run(opt),
        Err(err) => {
            eprintln!("error: {err}\n");
            eprint!("{USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn no_args_and_smoke_select_the_offline_smoke_check() {
        assert_eq!(parse_args(&[]).unwrap(), Command::Smoke);
        assert_eq!(parse_args(&args(&["--smoke"])).unwrap(), Command::Smoke);
        assert!(parse_args(&args(&["--smoke", "--run", "1"])).is_err());
    }

    #[test]
    fn engine_flags_parse_into_typed_options() {
        let parsed = parse_args(&args(&[
            "--lib-dir",
            "/tmp/lib",
            "--apk",
            "/tmp/base.apk",
            "--profile",
            "alice",
            "--join-url",
            "roblox://experiences/start?placeId=1818",
            "--cookie-env",
            "ROBLOX_COOKIE",
            "--graphics-mode",
            "cpu-render",
            "--fps",
            "12",
            "--run",
            "45",
            "--host-libc",
            "--report-unimplemented",
        ]))
        .unwrap();
        let Command::Engine(opt) = parsed else {
            panic!("expected engine command");
        };
        assert_eq!(opt.lib_dir, std::path::PathBuf::from("/tmp/lib"));
        assert_eq!(opt.apk, Some(std::path::PathBuf::from("/tmp/base.apk")));
        assert_eq!(opt.profile, "alice");
        assert_eq!(opt.join_url.unwrap().scheme(), "roblox");
        assert_eq!(opt.cookie_env.as_deref(), Some("ROBLOX_COOKIE"));
        assert_eq!(opt.graphics_mode, GraphicsMode::CpuRender);
        assert_eq!(opt.fps, 12);
        assert_eq!(opt.run_seconds, 45);
        assert!(opt.host_libc);
        assert!(opt.report_unimplemented);
    }

    #[test]
    fn engine_defaults_are_headless_and_require_lib_dir() {
        let parsed = parse_args(&args(&["--lib-dir", "lib"])).unwrap();
        let Command::Engine(opt) = parsed else {
            panic!("expected engine command");
        };
        assert_eq!(opt.profile, "default");
        assert_eq!(opt.graphics_mode, GraphicsMode::Minimal);
        assert_eq!(opt.fps, 5);
        assert_eq!(opt.run_seconds, 15);
        assert!(parse_args(&args(&[])).is_ok());
        assert!(parse_args(&args(&["--profile", "default"])).is_err());
    }

    #[test]
    fn invalid_engine_flag_values_are_refused() {
        for bad in [
            vec!["--lib-dir", "lib", "--profile", "../escape"],
            vec!["--lib-dir", "lib", "--graphics-mode", "vulkan"],
            vec!["--lib-dir", "lib", "--fps", "0"],
            vec!["--lib-dir", "lib", "--fps", "241"],
            vec!["--lib-dir", "lib", "--run", "soon"],
            vec!["--lib-dir", "lib", "--join-url", "https://example.com"],
            vec!["--lib-dir", "lib", "--cookie-env", "BAD=NAME"],
            vec!["--lib-dir", "lib", "--unknown"],
        ] {
            assert!(parse_args(&args(&bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn fetch_apk_flags_parse_and_validate_hash() {
        let hash = crate::sha256::Sha256Hash::of(b"apk").to_string();
        let parsed = parse_args(&args(&[
            "fetch-apk",
            "--apk-url",
            "https://example.invalid/base.apk",
            "--sha256",
            &hash,
            "--dest",
            "/tmp/out",
        ]))
        .unwrap();
        let Command::FetchApk(opt) = parsed else {
            panic!("expected fetch-apk");
        };
        assert_eq!(
            opt.apk_url.as_deref(),
            Some("https://example.invalid/base.apk")
        );
        assert_eq!(opt.sha256, Some(Sha256Hash::of(b"apk")));
        assert_eq!(opt.dest, Some(std::path::PathBuf::from("/tmp/out")));
        assert!(parse_args(&args(&["fetch-apk", "--sha256", "not-a-hash"])).is_err());
        assert!(parse_args(&args(&["fetch-apk", "--bogus"])).is_err());
    }

    #[test]
    fn help_is_recognised() {
        assert_eq!(parse_args(&args(&["--help"])).unwrap(), Command::Help);
        assert_eq!(
            parse_args(&args(&["fetch-apk", "--help"])).unwrap(),
            Command::Help
        );
    }
}

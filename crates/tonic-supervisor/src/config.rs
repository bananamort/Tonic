//! Manifest schema, validation, and isolated per-instance directory layout.
//!
//! Every instance gets `<root>/<name>/` with its own `flags.json`, worker log,
//! `control.sock`, runtime `.lock`, and `TONIC_FILES_DIR` (`<dir>/data`).
//! Instance names share the runtime's profile-name rules; duplicates are
//! rejected before anything is spawned, so two workers can never be pointed at
//! one profile directory.

use crate::restart::RestartPolicy;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const DEFAULT_BACKOFF_MS: u64 = 250;
pub const DEFAULT_MAX_BACKOFF_MS: u64 = 10_000;
pub const MAX_BACKOFF_MS: u64 = 3_600_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub root: Option<PathBuf>,
    #[serde(default)]
    pub worker: WorkerSpec,
    pub instances: Vec<InstanceConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkerSpec {
    #[serde(default = "default_program")]
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
}

impl Default for WorkerSpec {
    fn default() -> Self {
        Self {
            program: default_program(),
            args: Vec::new(),
        }
    }
}

fn default_program() -> String {
    "tonic-runtime".into()
}

fn default_backoff_ms() -> u64 {
    DEFAULT_BACKOFF_MS
}

fn default_max_backoff_ms() -> u64 {
    DEFAULT_MAX_BACKOFF_MS
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InstanceConfig {
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub proxy: Option<String>,
    #[serde(default)]
    pub netns: Option<String>,
    #[serde(default)]
    pub restart: RestartPolicy,
    #[serde(default)]
    pub max_retries: Option<u32>,
    #[serde(default = "default_backoff_ms")]
    pub backoff_ms: u64,
    #[serde(default = "default_max_backoff_ms")]
    pub max_backoff_ms: u64,
    #[serde(default)]
    pub flags: BTreeMap<String, String>,
    #[serde(default)]
    pub cookie_env: Option<String>,
    #[serde(default)]
    pub device_profile: Option<String>,
}

/// Per-instance paths derived from a validated name under `root`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstancePaths {
    pub root: PathBuf,
    pub name: String,
    pub dir: PathBuf,
    pub data_dir: PathBuf,
    pub flags_path: PathBuf,
    pub log_path: PathBuf,
    pub state_path: PathBuf,
    pub control_socket: PathBuf,
    pub lock_path: PathBuf,
}

impl InstancePaths {
    pub fn resolve(root: &Path, name: &str) -> Result<Self, String> {
        if !tonic_core::profile::is_valid_name(name) {
            return Err(format!(
                "instance name {name:?} is not usable; use 1..=64 letters, digits, - or _"
            ));
        }
        let dir = root.join(name);
        Ok(Self {
            root: root.to_path_buf(),
            name: name.to_string(),
            data_dir: dir.join("data"),
            flags_path: dir.join("flags.json"),
            log_path: dir.join("worker.log"),
            state_path: dir.join("supervisor-state.json"),
            control_socket: dir.join("control.sock"),
            lock_path: dir.join(".lock"),
            dir,
        })
    }

    /// Create the owner-only instance directory layout and write `flags.json`.
    pub fn prepare(&self, flags: &BTreeMap<String, String>) -> Result<(), String> {
        ensure_owner_dir(&self.dir)?;
        ensure_owner_dir(&self.data_dir)?;
        write_private_file(
            &self.flags_path,
            format!(
                "{}\n",
                serde_json::to_string_pretty(flags).map_err(|e| e.to_string())?
            )
            .as_bytes(),
        )?;
        // Create the log owner-only up front so even a failed spawn has a log
        // file with the right mode for the supervisor to append diagnostics.
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(&self.log_path)
            .map_err(|e| format!("could not create {}: {e}", self.log_path.display()))?;
        std::fs::set_permissions(&self.log_path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("could not restrict {}: {e}", self.log_path.display()))?;
        drop(log);
        Ok(())
    }
}

pub fn ensure_owner_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(dir)
            .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    }
    if !dir.is_dir() {
        return Err(format!("{} is not a directory", dir.display()));
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("could not restrict {}: {e}", dir.display()))
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("file")
    ));
    {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
        use std::io::Write;
        file.write_all(bytes)
            .map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("could not sync {}: {e}", tmp.display()))?;
    }
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("could not restrict {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("could not install {}: {e}", path.display()))
}

pub fn validate_netns(name: &str) -> Result<(), String> {
    let valid = !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if !valid {
        return Err(format!(
            "netns name {name:?} is not usable; use 1..=64 letters, digits, -, _ or . without a leading -"
        ));
    }
    Ok(())
}

fn validate_proxy(proxy: &str) -> Result<(), String> {
    if proxy.is_empty()
        || proxy.chars().any(|c| c.is_control() || c.is_whitespace())
        || !proxy.contains("://")
    {
        return Err(
            "proxy must be a non-empty URL (for example socks5://host:1080); value not shown"
                .into(),
        );
    }
    Ok(())
}

fn validate_args(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("worker args must not contain NUL bytes".into());
    }
    Ok(())
}

fn valid_cookie_env_name(var: &str) -> bool {
    !var.is_empty()
        && !var.contains('=')
        && !var
            .chars()
            .any(|c| c == '\0' || c.is_whitespace() || c.is_control())
}

fn flag_occurrences(args: &[String], flag: &str) -> usize {
    let prefix = format!("{flag}=");
    args.iter()
        .filter(|arg| arg.as_str() == flag || arg.starts_with(&prefix))
        .count()
}

fn has_cookie_env_arg(args: &[String]) -> bool {
    flag_occurrences(args, "--cookie-env") > 0
}

fn has_device_profile_arg(args: &[String]) -> bool {
    flag_occurrences(args, "--device-profile") > 0
}

/// Reject flags the supervisor owns (`--profile`, `--control-socket`) in worker
/// or instance args, and duplicate `--cookie-env`/`--device-profile` flags.
fn validate_managed_args(context: &str, args: &[String]) -> Result<(), String> {
    for managed in ["--profile", "--control-socket"] {
        if flag_occurrences(args, managed) > 0 {
            return Err(format!(
                "{context} must not pass supervisor-managed {managed}"
            ));
        }
    }
    for managed in ["--cookie-env", "--device-profile"] {
        if flag_occurrences(args, managed) > 1 {
            return Err(format!("{context} must not pass {managed} more than once"));
        }
    }
    Ok(())
}

fn root_permission_warning(root: &Path) -> Result<Option<String>, String> {
    let mode = std::fs::metadata(root)
        .map_err(|e| format!("could not inspect root {}: {e}", root.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        Ok(Some(format!(
            "root {} has permissions {:04o} (group/other bits set); consider chmod 700",
            root.display(),
            mode & 0o777
        )))
    } else {
        Ok(None)
    }
}

/// Validate a parsed manifest before any directory is created or process is
/// spawned. Error messages name the instance/field but never echo proxy
/// URLs, cookie values, or WG material.
pub fn validate_manifest(manifest: &Manifest) -> Result<(), String> {
    if manifest.worker.program.trim().is_empty() {
        return Err("worker.program must not be empty".into());
    }
    validate_args(&manifest.worker.args)?;
    validate_managed_args("worker.args", &manifest.worker.args)?;
    if manifest.instances.is_empty() {
        return Err("manifest must define at least one instance".into());
    }
    let mut seen = BTreeSet::new();
    for instance in &manifest.instances {
        if !tonic_core::profile::is_valid_name(&instance.name) {
            return Err(format!(
                "instance name {:?} is not usable; use 1..=64 letters, digits, - or _",
                instance.name
            ));
        }
        if !seen.insert(instance.name.as_str()) {
            return Err(format!("duplicate instance name {:?}", instance.name));
        }
        validate_args(&instance.args)?;
        validate_managed_args(
            &format!("instance {:?} args", instance.name),
            &instance.args,
        )?;
        if let Some(proxy) = &instance.proxy {
            validate_proxy(proxy)
                .map_err(|e| format!("instance {:?} invalid proxy: {e}", instance.name))?;
        }
        if let Some(netns) = &instance.netns {
            validate_netns(netns).map_err(|e| format!("instance {:?}: {e}", instance.name))?;
        }
        if instance.backoff_ms == 0 {
            return Err(format!(
                "instance {:?} backoff_ms must be at least 1",
                instance.name
            ));
        }
        if instance.max_backoff_ms < instance.backoff_ms {
            return Err(format!(
                "instance {:?} max_backoff_ms must be >= backoff_ms",
                instance.name
            ));
        }
        if instance.max_backoff_ms > MAX_BACKOFF_MS {
            return Err(format!(
                "instance {:?} max_backoff_ms must be <= {MAX_BACKOFF_MS}",
                instance.name
            ));
        }
        if let Some(id) = &instance.device_profile {
            tonic_core::device_profile::get(id).ok_or_else(|| {
                format!(
                    "instance {:?} unknown device_profile {:?}; known: {}",
                    instance.name,
                    id,
                    tonic_core::device_profile::id_list()
                )
            })?;
            if has_device_profile_arg(&manifest.worker.args) {
                return Err(format!(
                    "instance {:?} sets device_profile but worker.args also passes --device-profile",
                    instance.name
                ));
            }
            if has_device_profile_arg(&instance.args) {
                return Err(format!(
                    "instance {:?} sets device_profile but args also passes --device-profile",
                    instance.name
                ));
            }
        }
        if let Some(var) = &instance.cookie_env {
            if !valid_cookie_env_name(var) {
                return Err(format!(
                    "instance {:?} cookie_env must be a non-empty environment variable name without whitespace, NUL, or =",
                    instance.name
                ));
            }
            if has_cookie_env_arg(&manifest.worker.args) {
                return Err(format!(
                    "instance {:?} sets cookie_env but worker.args also passes --cookie-env",
                    instance.name
                ));
            }
            if has_cookie_env_arg(&instance.args) {
                return Err(format!(
                    "instance {:?} sets cookie_env but args also passes --cookie-env",
                    instance.name
                ));
            }
        }
        if !instance.flags.is_empty() {
            let json = serde_json::to_string(&instance.flags)
                .map_err(|e| format!("instance {:?} flags: {e}", instance.name))?;
            tonic_core::fflags::parse_and_validate(&json)
                .map_err(|e| format!("instance {:?} invalid flags: {e}", instance.name))?;
        }
    }
    Ok(())
}

/// Load and validate a JSON manifest.
pub fn load_manifest(path: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read manifest {}: {e}", path.display()))?;
    let manifest: Manifest = serde_json::from_str(&text)
        .map_err(|e| format!("manifest {} is not valid JSON: {e}", path.display()))?;
    validate_manifest(&manifest)?;
    Ok(manifest)
}

/// Load one `InstanceConfig` JSON document (the `add --config <instance.json>`
/// form) and validate it with the same rules as a manifest instance. The
/// supervisor revalidates against its actual `worker.args` before adding it.
pub fn load_instance_config(path: &Path) -> Result<InstanceConfig, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("could not read instance config {}: {e}", path.display()))?;
    let config: InstanceConfig = serde_json::from_str(&text)
        .map_err(|e| format!("instance config {} is not valid JSON: {e}", path.display()))?;
    let manifest = Manifest {
        root: None,
        worker: WorkerSpec::default(),
        instances: vec![config.clone()],
    };
    validate_manifest(&manifest)?;
    Ok(config)
}

/// Resolve `--root` or `manifest.root` to an absolute directory, creating it
/// owner-only when absent. A CLI root is relative to the current directory; a
/// manifest root is relative to the manifest file's directory.
pub fn resolve_root(
    manifest: &Manifest,
    manifest_path: &Path,
    cli_root: Option<&Path>,
) -> Result<PathBuf, String> {
    let (raw, base) = match cli_root {
        Some(root) => (root.to_path_buf(), PathBuf::new()),
        None => {
            let Some(root) = &manifest.root else {
                return Err("no instance root: pass --root or set root in the manifest".into());
            };
            let base = manifest_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (root.clone(), base)
        }
    };
    let joined = if raw.is_absolute() {
        raw
    } else if base.as_os_str().is_empty() {
        std::env::current_dir()
            .map_err(|e| format!("could not read current directory: {e}"))?
            .join(raw)
    } else {
        base.join(raw)
    };
    let created = !joined.exists();
    if created {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(&joined)
            .map_err(|e| format!("could not create root {}: {e}", joined.display()))?;
        std::fs::set_permissions(&joined, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("could not restrict root {}: {e}", joined.display()))?;
    }
    if !joined.is_dir() {
        return Err(format!("root {} is not a directory", joined.display()));
    }
    if !created {
        let warning = root_permission_warning(&joined)?;
        if let Some(warning) = warning {
            eprintln!("warning: {warning}");
        }
    }
    std::fs::canonicalize(&joined)
        .map_err(|e| format!("could not canonicalize root {}: {e}", joined.display()))
}

pub fn admin_socket_path(root: &Path) -> PathBuf {
    root.join("supervisor.sock")
}

pub fn run_dir(root: &Path, name: &str) -> Result<InstancePaths, String> {
    InstancePaths::resolve(root, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(name: &str) -> InstanceConfig {
        InstanceConfig {
            name: name.into(),
            args: Vec::new(),
            proxy: None,
            netns: None,
            restart: RestartPolicy::Never,
            max_retries: None,
            backoff_ms: DEFAULT_BACKOFF_MS,
            max_backoff_ms: DEFAULT_MAX_BACKOFF_MS,
            flags: BTreeMap::new(),
            cookie_env: None,
            device_profile: None,
        }
    }

    fn manifest(instances: Vec<InstanceConfig>) -> Manifest {
        Manifest {
            root: None,
            worker: WorkerSpec::default(),
            instances,
        }
    }

    #[test]
    fn rejects_duplicate_and_path_like_names() {
        let dup = manifest(vec![instance("alpha"), instance("alpha")]);
        let err = validate_manifest(&dup).unwrap_err();
        assert!(err.contains("duplicate instance name"), "{err}");

        for bad in [
            "",
            "..",
            "../escape",
            "a/b",
            "with space",
            "with.dot",
            "semi;",
        ] {
            let err = validate_manifest(&manifest(vec![instance(bad)])).unwrap_err();
            assert!(err.contains("not usable"), "{bad:?}: {err}");
            assert!(InstancePaths::resolve(Path::new("/tmp/root"), bad).is_err());
        }
    }

    #[test]
    fn validates_backoff_retry_proxy_netns_flags_and_cookie_env() {
        let mut bad = instance("a");
        bad.backoff_ms = 0;
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        let mut bad = instance("a");
        bad.backoff_ms = 100;
        bad.max_backoff_ms = 50;
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        let mut bad = instance("a");
        bad.max_backoff_ms = MAX_BACKOFF_MS + 1;
        bad.backoff_ms = MAX_BACKOFF_MS;
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        for proxy in [
            "",
            "not a url",
            "socks5://host has space",
            "http://x\nInjected: 1",
        ] {
            let mut bad = instance("a");
            bad.proxy = Some(proxy.into());
            let err = validate_manifest(&manifest(vec![bad])).unwrap_err();
            assert!(err.contains("invalid proxy"), "{proxy:?}: {err}");
            assert!(
                !err.contains("Injected"),
                "error must not echo proxy: {err}"
            );
        }

        for netns in ["", "-leading", "../x", "a/b", "with space"] {
            let mut bad = instance("a");
            bad.netns = Some(netns.into());
            assert!(validate_manifest(&manifest(vec![bad])).is_err());
        }
        for netns in ["tonic-a", "ns_1.2"] {
            let mut good = instance("a");
            good.netns = Some(netns.into());
            validate_manifest(&manifest(vec![good])).unwrap();
        }

        let mut bad = instance("a");
        bad.cookie_env = Some("BAD=NAME".into());
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        let mut bad = instance("a");
        bad.flags
            .insert("DFIntTaskSchedulerTargetFps".into(), "not-int".into());
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        let mut bad = instance("a");
        bad.device_profile = Some("cordial-pc".into());
        let err = validate_manifest(&manifest(vec![bad])).unwrap_err();
        assert!(err.contains("unknown device_profile"), "{err}");
        assert!(err.contains("pixel-8"), "{err}");

        let mut bad = instance("a");
        bad.device_profile = Some("pixel-8".into());
        bad.args = vec!["--device-profile".into(), "pixel-7a".into()];
        assert!(validate_manifest(&manifest(vec![bad])).is_err());

        let mut good = instance("a");
        good.flags
            .insert("DFIntTaskSchedulerTargetFps".into(), "8".into());
        good.proxy = Some("socks5://user:secret@127.0.0.1:1080".into());
        good.max_retries = Some(3);
        good.restart = RestartPolicy::OnFailure;
        good.device_profile = Some("galaxy-tab-s9".into());
        validate_manifest(&manifest(vec![good])).unwrap();
    }

    #[test]
    fn rejects_supervisor_managed_and_duplicate_managed_args() {
        for bad in [
            vec!["--profile".to_string(), "alpha".to_string()],
            vec!["--profile=beta".to_string()],
            vec!["--control-socket".to_string(), "/tmp/x.sock".to_string()],
            vec!["--control-socket=/tmp/x.sock".to_string()],
            vec![
                "--cookie-env".to_string(),
                "ONE".to_string(),
                "--cookie-env=SECOND".to_string(),
            ],
            vec![
                "--device-profile".to_string(),
                "pixel-8".to_string(),
                "--device-profile=pixel-7a".to_string(),
            ],
        ] {
            let mut cfg = instance("a");
            cfg.args = bad.clone();
            assert!(
                validate_manifest(&manifest(vec![cfg])).is_err(),
                "{bad:?} must be rejected"
            );
        }
        let mut cfg = instance("a");
        cfg.args = vec!["--cookie-env".into(), "ROBLOX_COOKIE".into()];
        validate_manifest(&manifest(vec![cfg])).unwrap();
    }

    #[test]
    fn cookie_env_rejects_bad_names_and_conflicting_args() {
        for bad in [
            "",
            "BAD=NAME",
            "WITH SPACE",
            "TAB\tNAME",
            "NL\nNAME",
            "NUL\0NAME",
        ] {
            let mut cfg = instance("a");
            cfg.cookie_env = Some(bad.into());
            let err = validate_manifest(&manifest(vec![cfg])).unwrap_err();
            assert!(err.contains("cookie_env"), "{bad:?}: {err}");
        }

        for conflict in [
            vec!["--cookie-env".to_string(), "ROBLOX_COOKIE".to_string()],
            vec!["--cookie-env=ROBLOX_COOKIE".to_string()],
        ] {
            let mut cfg = instance("a");
            cfg.cookie_env = Some("ROBLOX_COOKIE".into());
            cfg.args = conflict.clone();
            let err = validate_manifest(&manifest(vec![cfg])).unwrap_err();
            assert!(err.contains("--cookie-env"), "{conflict:?}: {err}");

            let mut cfg = instance("a");
            cfg.cookie_env = Some("ROBLOX_COOKIE".into());
            let mut m = manifest(vec![cfg]);
            m.worker.args = conflict;
            let err = validate_manifest(&m).unwrap_err();
            assert!(err.contains("worker.args"), "{err}");
        }

        let mut cfg = instance("a");
        cfg.cookie_env = Some("ROBLOX_COOKIE".into());
        validate_manifest(&manifest(vec![cfg])).unwrap();

        let mut cfg = instance("a");
        cfg.args = vec!["--cookie-env".into(), "ROBLOX_COOKIE".into()];
        validate_manifest(&manifest(vec![cfg])).unwrap();
    }

    #[test]
    fn resolve_root_creates_private_new_root_and_warns_for_existing_loose_root() {
        let base = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let base_dir = base.join(format!("tc-sup-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base_dir);
        std::fs::create_dir_all(&base_dir).unwrap();

        let new_root = base_dir.join("new-root");
        let mut m = manifest(vec![instance("alpha")]);
        m.root = Some(new_root.clone());
        let resolved = resolve_root(&m, &base_dir.join("manifest.json"), None).unwrap();
        assert_eq!(resolved, std::fs::canonicalize(&new_root).unwrap());
        assert_eq!(
            std::fs::metadata(&new_root).unwrap().permissions().mode() & 0o777,
            0o700
        );

        let existing = base_dir.join("existing");
        std::fs::create_dir_all(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(root_permission_warning(&existing).unwrap().is_some());
        let mut m = manifest(vec![instance("alpha")]);
        m.root = Some(existing.clone());
        resolve_root(&m, &base_dir.join("manifest.json"), None).unwrap();
        assert_eq!(
            std::fs::metadata(&existing).unwrap().permissions().mode() & 0o777,
            0o755,
            "existing root must not be chmodded"
        );
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(root_permission_warning(&existing).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn writes_owner_only_instance_layout() {
        let base = if Path::new("/tmp").is_dir() {
            PathBuf::from("/tmp")
        } else {
            std::env::temp_dir()
        };
        let root = base.join(format!("tc-sup-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let paths = InstancePaths::resolve(&root, "alpha").unwrap();
        let mut flags = BTreeMap::new();
        flags.insert("DFIntTaskSchedulerTargetFps".into(), "6".into());
        paths.prepare(&flags).unwrap();
        assert_eq!(
            std::fs::metadata(&paths.dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(&paths.flags_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let text = std::fs::read_to_string(&paths.flags_path).unwrap();
        assert!(text.contains("DFIntTaskSchedulerTargetFps"));
        assert_eq!(paths.control_socket, paths.dir.join("control.sock"));
        assert_eq!(paths.lock_path, paths.dir.join(".lock"));
        assert_eq!(paths.data_dir, paths.dir.join("data"));
        let _ = std::fs::remove_dir_all(&root);
    }
}

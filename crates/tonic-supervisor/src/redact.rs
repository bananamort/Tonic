//! Redaction for supervisor logs and worker output.
//!
//! Finds literal secrets from configured proxy URLs, cookie environment
//! variables referenced by workers, and WireGuard config material, replacing
//! them with `[REDACTED]`. Supervisor status responses never include these
//! values; this guards the log files that capture worker stdout/stderr too.
//! No secret is ever logged by this module.

use crate::config::Manifest;

#[derive(Debug, Clone, Default)]
pub struct Redactor {
    secrets: Vec<String>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Collect secrets from the current process environment.
    pub fn from_environment(manifest: &Manifest) -> Self {
        Self::from_lookup(manifest, |name| std::env::var(name).ok())
    }

    /// Testable constructor with an injected environment lookup.
    pub fn from_lookup<F>(manifest: &Manifest, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut redactor = Self::new();
        for instance in &manifest.instances {
            if let Some(proxy) = instance.proxy.as_deref() {
                redactor.add_proxy(proxy);
            }
        }
        let mut cookie_vars: Vec<String> = Vec::new();
        collect_cookie_env_from_args(&manifest.worker.args, &mut cookie_vars);
        for instance in &manifest.instances {
            if let Some(var) = &instance.cookie_env {
                cookie_vars.push(var.clone());
            }
            collect_cookie_env_from_args(&instance.args, &mut cookie_vars);
        }
        cookie_vars.push("ROBLOX_COOKIE".into());
        cookie_vars.sort();
        cookie_vars.dedup();
        for var in cookie_vars {
            if let Some(value) = lookup(&var) {
                let trimmed = value.trim();
                redactor.add_secret(trimmed);
                if trimmed != value {
                    redactor.add_secret(&value);
                }
            }
        }
        if let Some(wg) = lookup("WG_CONF") {
            redactor.add_wg_conf(&wg);
        }
        redactor.finish();
        redactor
    }

    pub fn add_secret(&mut self, secret: &str) {
        if secret.is_empty() {
            return;
        }
        if !self.secrets.iter().any(|existing| existing == secret) {
            self.secrets.push(secret.to_string());
        }
    }

    fn add_proxy(&mut self, proxy: &str) {
        self.add_secret(proxy);
        let Some((scheme, rest)) = proxy.split_once("://") else {
            return;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        if let Some((userinfo, _hostport)) = authority.rsplit_once('@') {
            self.add_secret(userinfo);
            if let Some((user, password)) = userinfo.split_once(':') {
                if user.len() >= 4 {
                    self.add_secret(user);
                }
                self.add_secret(password);
            } else if userinfo.len() >= 4 {
                self.add_secret(userinfo);
            }
        }
        let _ = scheme;
    }

    fn add_wg_conf(&mut self, wg: &str) {
        self.add_secret(wg);
        for line in wg.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            self.add_secret(line);
            if let Some((key, value)) = line.split_once('=') {
                let key_lower = key.trim().to_ascii_lowercase();
                let value = value.trim();
                if !value.is_empty() && key_lower.contains("key") {
                    self.add_secret(value);
                }
                if !value.is_empty() && !matches!(key.trim(), "Address" | "AllowedIPs" | "DNS") {
                    // Redact values too, so e.g. `Endpoint = 1.2.3.4:51820` does
                    // not leak through a slightly different formatting.
                    if key_lower.contains("endpoint") || key_lower.contains("key") {
                        self.add_secret(value);
                    }
                }
            }
        }
    }

    fn finish(&mut self) {
        self.secrets
            .sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        self.secrets.dedup();
    }

    pub fn redact(&self, text: &str) -> String {
        let mut out = text.to_string();
        for secret in &self.secrets {
            if !secret.is_empty() && out.contains(secret) {
                out = out.replace(secret, "[REDACTED]");
            }
        }
        out
    }

    pub fn redact_bytes_lossy(&self, bytes: &[u8]) -> String {
        self.redact(&String::from_utf8_lossy(bytes))
    }
}

fn collect_cookie_env_from_args(args: &[String], out: &mut Vec<String>) {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--cookie-env" {
            if let Some(var) = iter.next() {
                if !var.is_empty() && !var.contains('=') {
                    out.push(var.clone());
                }
            }
        } else if let Some(var) = arg.strip_prefix("--cookie-env=") {
            if !var.is_empty() && !var.contains('=') {
                out.push(var.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{InstanceConfig, WorkerSpec};
    use crate::restart::RestartPolicy;
    use std::collections::BTreeMap;

    fn manifest(proxy: &str, cookie_env: &str) -> Manifest {
        Manifest {
            root: None,
            worker: WorkerSpec::default(),
            instances: vec![InstanceConfig {
                name: "alpha".into(),
                args: vec!["--cookie-env".into(), cookie_env.into()],
                proxy: Some(proxy.into()),
                netns: None,
                restart: RestartPolicy::Never,
                max_retries: None,
                backoff_ms: 250,
                max_backoff_ms: 1000,
                flags: BTreeMap::new(),
                cookie_env: None,
                device_profile: None,
            }],
        }
    }

    #[test]
    fn redacts_proxy_credentials_cookie_and_wg_material() {
        let proxy = "socks5://alice:hunter2-secret@proxy.example:1080";
        let m = manifest(proxy, "ACCT_COOKIE");
        let wg = "[Interface]\nPrivateKey = ABCDEFprivatekey123=\nAddress = 10.0.0.2/32\n[Peer]\nPresharedKey = SHAREDkey456=\nEndpoint = 203.0.113.9:51820";
        let r = Redactor::from_lookup(&m, |name| match name {
            "ACCT_COOKIE" => Some("COOKIE_SECRET_VALUE".into()),
            "WG_CONF" => Some(wg.into()),
            _ => None,
        });
        let line = format!(
            "env TONIC_PROXY={proxy} cookie=COOKIE_SECRET_VALUE key=ABCDEFprivatekey123= shared=SHAREDkey456= endpoint=203.0.113.9:51820"
        );
        let out = r.redact(&line);
        for secret in [
            "hunter2-secret",
            "alice",
            proxy,
            "COOKIE_SECRET_VALUE",
            "ABCDEFprivatekey123=",
            "SHAREDkey456=",
            "203.0.113.9:51820",
        ] {
            assert!(!out.contains(secret), "{secret} leaked in {out}");
        }
        assert!(out.contains("[REDACTED]"));
        assert_eq!(r.redact("ordinary log line"), "ordinary log line");
    }

    #[test]
    fn redacts_credentials_from_common_args_cookie_env() {
        let mut m = manifest("http://u:pw@host:8080", "UNUSED");
        m.worker.args = vec!["--cookie-env=COMMON_COOKIE".into()];
        let r = Redactor::from_lookup(&m, |name| match name {
            "COMMON_COOKIE" => Some("common-secret".into()),
            "ROBLOX_COOKIE" => Some("robox-secret".into()),
            _ => None,
        });
        let out = r.redact("common-secret and robox-secret and pw");
        assert!(!out.contains("common-secret"), "{out}");
        assert!(!out.contains("robox-secret"), "{out}");
        assert!(!out.contains(" pw"), "{out}");
    }
}

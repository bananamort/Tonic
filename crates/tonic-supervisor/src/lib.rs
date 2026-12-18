//! Tonic's multi-instance supervisor crate.
//!
//! Spawns and supervises `N` isolated `tonic-runtime` workers, each with its
//! own profile/files directories, `flags.json`, owner-only control socket,
//! lock, log, optional proxy environment, and optional network namespace.
//! Restart policies are `never`, `on-failure`, and `always`, with bounded
//! exponential backoff and an optional `max_retries` cap; operator stop and
//! supervisor shutdown always override restarts.
//!
//! **Egress note:** `TONIC_PROXY` (plus the `ALL_PROXY`/`HTTP_PROXY`/
//! `HTTPS_PROXY` variants) is set per child for Rust `ureq` HTTP fetches only.
//! `libroblox.so`'s C++ TCP and RakNet UDP game traffic does not read those
//! variables and requires OS-level routing such as `--netns <name>`
//! (`ip netns exec`), WireGuard, or an external transparent proxy. The
//! supervisor never logs cookie env values, proxy credentials, or WG keys.

#![deny(unsafe_code)]

pub mod cli;
pub mod config;
pub mod process;
pub mod protocol;
pub mod redact;
pub mod restart;

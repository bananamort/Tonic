#![forbid(unsafe_code)]

//! Pure-safe control-plane primitives for Tonic:
//! deeplink translation, cookie normalization, FFlag validation, and supervisor IPC framing.

pub mod cookies;
pub mod deeplink;
pub mod fflags;
pub mod ipc;

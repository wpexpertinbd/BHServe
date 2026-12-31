//! What `bhserve-admin` and its callers share. The program itself is `main.rs`; docs/PHASE2-RUST-ENGINE.md says why.
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::panic))]

#[cfg(unix)]
pub mod ask;
pub mod overwrite;
pub mod ports;
pub mod signature;
pub mod tasks;

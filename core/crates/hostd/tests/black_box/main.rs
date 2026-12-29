//! `fugue-hostd` as a process: each test starts the real binary on a scratch data directory of its
//! own, with a scratch home and a `PATH` that holds only what the test put there.

#![allow(clippy::disallowed_methods)]
#![cfg(any(target_os = "linux", target_os = "macos"))]
// The whole binary is test code.
#![allow(clippy::unwrap_used, clippy::panic)]

mod child;
mod limits;
mod parent;
mod principal;
mod sessions;
mod support;
mod vendor;
mod wire;

mod gh;
mod process;
mod shutdown;
mod snapshots;
mod startup;

//! `fugue-hostd` as a process: each test starts the real binary on a scratch data directory of its
//! own, with a scratch home and a `PATH` that holds only what the test put there.

#![allow(clippy::disallowed_methods)]
// Linux, where these cases were proven before: much of them is the adoption of orphans and the
// kernel's word on a peer, which macOS has no part of.
#![cfg(target_os = "linux")]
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

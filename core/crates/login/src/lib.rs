//! Purpose: one sign-in of a vendor CLI through the CLI's own login command: one per vendor, its
//! output relayed to the client, a pasted code passed to its stdin, a cancel and a timeout, and
//! success only when the CLI's status command says so. The Rust port of
//! `internal/app/{login_service,login_code}.go` (FUG-626).
//! Owner: vendor accounts.
//! Callers: `fugue-hostd`, which serves `fugue.accounts.v1` over it.
//!
//! The host never reads, writes or parses a vendor credential and never opens a browser. What the
//! CLI prints and what is pasted back are held only in [`Secret`](fugue_platform::redact::Secret)
//! values or the bounded prompt, and reach the `login` topic and nothing else.

mod code;
mod port;
mod progress;
mod service;
mod slot;

pub use port::{BoxFuture, LoginControl, LoginVendor, Started};
pub use progress::{LoginState, Progress};
pub use service::{Caller, Config, LoginService, Publish};

#[cfg(test)]
mod tests;

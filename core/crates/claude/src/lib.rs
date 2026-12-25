//! Purpose: the Claude Code stream-json protocol: the frames written to the CLI, the reading of
//! its output and the mapping of every event, subagents included, into transcript items and
//! session observations. The Rust port of the protocol half of `internal/vendoradapter/claude`
//! (FUG-617); the process half (launch, settings, MCP wiring, permission round trips) is FUG-618.
//! Owner: vendor runtime.
//! Callers: the session runtime (FUG-621).
//!
//! Every byte of the CLI's output is untrusted: frames, nesting, counts, buffered partial text and
//! subagent depth are bounded, nothing is logged, and cleartext fields are redacted before they
//! leave. See `docs/ports.md` for where this is stricter than Go.

mod controls;
mod diff;
mod limits;
mod normalizer;
mod outbound;
mod redact;
mod session;
mod title;
mod tracked;
mod vendor_text;
mod wire;

pub use controls::*;
pub use normalizer::Normalizer;
pub use outbound::*;
pub use session::*;
pub use title::{TitleRequest, Titler};

#[cfg(test)]
mod tests;

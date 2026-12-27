//! Purpose: the platform ports the core's modules share: typed errors with stable codes, the clock,
//! identifiers and randomness, secrets, supervised tasks, the panic hook, the open file limit and
//! the list of the children this process started.
//! The Rust port of `internal/platform/{errcode,clock,ids,redact,supervise}`.
//! Owner: Fugue core maintainers (FUG-600).
//! Callers: every core crate that returns an error, reads time or randomness, holds a secret or
//! runs work in the background.

pub mod children;
pub mod clock;
pub mod errcode;
pub mod ids;
pub mod nofile;
pub mod panics;
pub mod redact;
pub mod supervise;

#[cfg(test)]
mod tests;

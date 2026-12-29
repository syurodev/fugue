//! Tests of the projection: the parity vectors written by the Go tests, and hostile input.

mod chips;
mod delta;
mod items;
mod limits;
mod parity;
mod real_cli;
mod redaction;
mod report;
mod safety;
mod support;

pub(crate) use support::{files, go_time, kind, phase, shared_text};

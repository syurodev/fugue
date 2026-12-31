//! Tests of the projection: the parity vectors recorded from the Go host, and hostile input.

mod chips;
mod delta;
mod items;
mod limits;
mod own_tools;
mod parity;
mod real_cli;
mod redaction;
mod report;
mod safety;
mod support;
mod turn;

pub(crate) use support::{files, go_time, kind, phase, shared_text};

//! Purpose: supervision of the processes the host spawns: spawn in an own process group (and a
//! systemd user scope on Linux), bounded stop, proof that the tree is gone, and the reaping of what
//! an earlier host left behind. The Rust port of `internal/process` (FUG-616).
//! Owner: Fugue core maintainers (FUG-616).
//! Callers: the vendor adapters and the host services that run commands.
//!
//! The rules every change keeps: nothing is signalled that the host did not spawn (or record as
//! spawned), a tree is proved gone only when it was read as empty, every wait is bounded, and no
//! argument, environment value or output reaches an error, a log event or `Debug`.
#![cfg(unix)]

mod adopt;
mod cgroup;
mod cgroup_walk;
mod env;
#[cfg(target_os = "linux")]
mod environ;
mod error;
mod host;
mod kill;
mod launch;
mod leader;
mod leaders;
#[cfg(target_os = "macos")]
mod macos;
mod monitor;
mod options;
mod orphan;
mod paths;
mod pipe;
mod process;
mod procfs;
mod procstat;
mod proof;
mod reader;
mod reap;
mod ring;
mod signal;
mod spawn;
mod stdin;
mod stop;
mod sweep;
mod table;
mod tracker;

#[doc(hidden)]
pub use adopt::reap_adopted;
pub use adopt::{adopt_orphans, kill_adopted};
pub use env::{default_allowlist, filter_env, Env};
pub use error::{kind_of, Kind};
pub use host::{Event, ProcessHost};
pub use leader::Exit;
pub use options::{FrameTap, Interrupt, Options, StopTimeouts, Stream};
pub use orphan::in_recorded_group;
pub use paths::Paths;
pub use pipe::OutputPipe;
pub use process::Process;
pub use proof::{Identity, ReapOutcome, Reason, StopOutcome, StopProof, StopStatus};
pub use reader::{LineReader, ReadError, MAX_FRAME_SIZE};
pub use reap::{reap, ReapOptions};
pub use ring::{RingBuffer, STDERR_RING_CAPACITY};
pub use stdin::Stdin;

#[cfg(test)]
mod tests;

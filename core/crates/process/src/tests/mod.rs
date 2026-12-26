//! Tests. A process is signalled here only if the test spawned it, directly or through its own
//! fake vendor, and it is found by the pid that vendor printed; nothing is found by name.

mod closing;
mod contained;
mod held;
mod io;
mod kill;
mod monitor;
mod orphan;
mod parity;
#[cfg(target_os = "linux")]
mod real;
mod reap;
mod refused;
mod review;
mod stop;
mod stray;
pub(crate) mod support;
mod sweep;
mod walk;

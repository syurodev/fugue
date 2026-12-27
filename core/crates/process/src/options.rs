//! What a spawn is given.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fugue_platform::errcode::Error;
use futures::future::BoxFuture;

use crate::env::Env;
use crate::paths::Paths;
use crate::stdin::Stdin;

/// A standard stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdin,
    Stdout,
    Stderr,
}

/// Receives raw frames and chunks. It must not block.
pub trait FrameTap: Send + Sync {
    fn tap(&self, stream: Stream, data: &[u8]);
}

/// The protocol level interrupt, tried before any signal.
pub type Interrupt = Arc<dyn Fn(Stdin) -> BoxFuture<'static, Result<(), Error>> + Send + Sync>;

/// The bounds of each stop step (vendor-runtime §8).
#[derive(Debug, Clone, Copy)]
pub struct StopTimeouts {
    /// Bounds the interrupt call, and then the wait after it.
    pub interrupt: Duration,
    pub sigint: Duration,
    pub sigterm: Duration,
    /// The wait for the tree to empty after `SIGKILL`.
    pub sigkill: Duration,
    /// The wait for stdout and stderr to end once the tree is gone.
    pub pipes: Duration,
}

impl Default for StopTimeouts {
    fn default() -> Self {
        Self {
            interrupt: Duration::from_secs(10),
            sigint: Duration::from_secs(5),
            sigterm: Duration::from_secs(5),
            sigkill: Duration::from_secs(1),
            pipes: Duration::from_secs(1),
        }
    }
}

/// The launch and supervision of one process. It has no `Debug`: arguments and environment may
/// hold secrets.
#[derive(Clone, Default)]
pub struct Options {
    pub argv: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// The whole environment of the child: nothing is inherited. Not kept once the child runs.
    pub env: Env,
    /// Names the scope unit `fugue-vendor-<id>.scope`. Required when a scope is used.
    pub session_id: String,
    /// Added to the environment to probe and use `systemd-run --user --scope`, which execs the
    /// binary in place, so it reaches the child too. Empty: no scope is attempted.
    pub xdg_runtime_dir: String,
    /// The systemd `MemoryMax` property, empty for none.
    pub memory_max: String,
    /// The systemd `CPUWeight` property, zero for none.
    pub cpu_weight: u32,
    pub paths: Paths,
    pub interrupt: Option<Interrupt>,
    /// Told the name of each escalation step before it is taken.
    pub on_escalation: Option<Arc<dyn Fn(&'static str) + Send + Sync>>,
    /// A tree the peer check never consults, such as a language server.
    pub stop_only: bool,
    /// The tree of a vendor's own run (FUG-655). A host that adopts orphans marks its
    /// environment: what it detaches is stopped with the tree and killed when the host exits. Not
    /// for the host's own commands, a login among them: what they leave running is left.
    pub claims_orphans: bool,
    /// Gives stderr to the caller as frames instead of draining it into the ring.
    pub stderr_lines: bool,
    pub frame_tap: Option<Arc<dyn FrameTap>>,
    /// Lowers the stdout frame limit; zero or a larger value keeps the maximum.
    pub stdout_frame_limit: usize,
    pub timeouts: StopTimeouts,
}

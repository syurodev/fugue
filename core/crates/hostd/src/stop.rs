//! How the process is told to end, and ends.
//!
//! The stop signals and the hard deadline run on a thread and a runtime of their own: a handler
//! that blocks a worker of the host's runtime can starve that runtime's timers and signals.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::signal::unix::{signal, Signal, SignalKind};
use tokio::time::Instant;

use fugue_platform::errcode::Error;
use fugue_rpc::{DEFAULT_DRAIN_TIMEOUT, DEFAULT_STRAGGLER_TIMEOUT};
use fugue_storage::Store;

use crate::config::LogLevel;
use crate::log::HostLogger;
use crate::state::HostState;

/// The longest a stop may take: the drain and the straggler wait of the server, the stop of the
/// vendor sessions, and a margin for them to end by themselves.
pub(crate) const STOP_DEADLINE: Duration = DEFAULT_DRAIN_TIMEOUT
    .saturating_add(DEFAULT_STRAGGLER_TIMEOUT)
    .saturating_add(crate::services::vendor::STOP_LIMIT)
    .saturating_add(STOP_MARGIN);
const STOP_MARGIN: Duration = Duration::from_secs(5);
/// 128 + SIGINT, the Go host's `exitInterrupted`.
const EXIT_INTERRUPTED: u8 = 130;

/// Ends the process without unwinding, so what it holds is released only when it is gone. The
/// vendor processes are killed first, and only the log is written: a write to a stderr nobody
/// reads could block for ever.
pub(crate) fn abandon(state: &HostState, logger: &HostLogger, message: &str) -> ! {
    state.before_forced_exit();
    logger.log(LogLevel::Error, message);
    std::process::exit(1)
}

/// The last step of a clean stop. The store is closed, which gives up the lock of the data
/// directory, only when no change of a workspace still runs. Otherwise, or when the store does not
/// close, `abandon` is told why and ends the process with the lock held: a change that comes back
/// late must find no other host on its files.
pub(crate) async fn close_store(store: &Store, workspaces: Result<(), Error>, deadline: Duration, abandon: impl FnOnce(&str)) {
    let closed = match workspaces {
        Err(err) => Err(format!("close the workspaces: {err}")),
        Ok(()) => store.close(deadline).await.map_err(|err| format!("close the store: {err}")),
    };
    if let Err(why) = closed {
        abandon(&why);
    }
}

struct Stop {
    interrupt: Signal,
    terminate: Signal,
}

/// Starts the stop thread and returns once it receives the signals. SIGINT or SIGTERM drains; a
/// second one ends the wait with the exit code the Go host gives that signal
/// (`cmd/fugue/serve.go`). A shutdown, by signal or by RPC, that has not ended the process within
/// `limit` exits 1. Every such exit keeps the directory lock until the process is gone, and leaves
/// the socket and `host.json` for the next start to replace.
///
/// The returned value is the exit code after a clean drain: that of the signal which asked for it,
/// and 0 without one.
pub(crate) fn watch_stop(state: Arc<HostState>, logger: Arc<HostLogger>, limit: Duration) -> std::io::Result<Arc<AtomicU8>> {
    let code = Arc::new(AtomicU8::new(0));
    let first = Arc::clone(&code);
    let (ready, registered) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new().name("stop".to_string()).spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(err) => {
                let _ = ready.send(Err(err));
                return;
            }
        };
        runtime.block_on(async move {
            let stop = signal(SignalKind::interrupt())
                .and_then(|interrupt| signal(SignalKind::terminate()).map(|terminate| Stop { interrupt, terminate }));
            match stop {
                Ok(stop) => {
                    let _ = ready.send(Ok(()));
                    stop.run(&state, &logger, limit, &first).await;
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        });
    })?;
    registered.recv().map_err(std::io::Error::other)??;
    Ok(code)
}

impl Stop {
    async fn run(mut self, state: &HostState, logger: &HostLogger, limit: Duration, first: &AtomicU8) {
        let mut shutdown = state.stream_end_rx();
        let mut signalled = false;
        let mut deadline = None;
        loop {
            let (code, reason) = tokio::select! {
                _ = self.interrupt.recv() => (EXIT_INTERRUPTED, "interrupt"),
                _ = self.terminate.recv() => (0, "terminated"),
                _ = shutdown.wait_for(|stop| *stop), if deadline.is_none() => {
                    deadline = Some(Instant::now() + limit);
                    continue;
                }
                () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    abandon(state, logger, "shutdown did not end in time; a request handler is still running")
                }
            };
            if signalled {
                state.before_forced_exit();
                logger.log(LogLevel::Warn, "second stop signal; ending the drain wait");
                std::process::exit(i32::from(code));
            }
            signalled = true;
            first.store(code, Ordering::Release);
            logger.log(LogLevel::Info, "stop signal; draining");
            state.trigger_shutdown(false, reason);
        }
    }
}

#[cfg(test)]
#[path = "tests/stop.rs"]
mod tests;

//! One `gh` process from its start to its stop, on a task that needs no caller.
//!
//! Callers: `gh`.

#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use fugue_process::{LineReader, Options, OutputPipe, Process, ProcessHost, ReadError};
use tokio::sync::{oneshot, Mutex, OwnedMutexGuard};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroize;

use super::{Failed, OUTPUT_LIMIT};

/// One `gh` at a time, in the order they asked.
#[derive(Default)]
pub(super) struct Turn {
    /// Held by the one that runs.
    pub(super) lock: Arc<Mutex<()>>,
    /// How many wait for it.
    #[cfg(test)]
    pub(super) queued: AtomicUsize,
}

impl Turn {
    pub(super) async fn take(&self) -> OwnedMutexGuard<()> {
        #[cfg(test)]
        self.queued.fetch_add(1, Ordering::SeqCst);
        let turn = Arc::clone(&self.lock).lock_owned().await;
        #[cfg(test)]
        self.queued.fetch_sub(1, Ordering::SeqCst);
        turn
    }
}

/// What a `gh` that ended gave.
pub(super) struct Ran {
    pub(super) stdout: Vec<u8>,
    pub(super) stderr: Vec<u8>,
    pub(super) code: i32,
}

/// What the task of one `gh` owns, so that it needs no caller.
pub(super) struct Run {
    pub(super) processes: ProcessHost,
    pub(super) options: Options,
    pub(super) hard: Duration,
    /// Cancelled when the host has waited long enough: the stop is then a kill.
    pub(super) cut: CancellationToken,
}

impl Run {
    pub(super) async fn finish(self, turn: OwnedMutexGuard<()>, answer: oneshot::Sender<Result<Ran, Failed>>) {
        let ran = self.ran().await;
        // The next may start before this one's caller reads its answer.
        drop(turn);
        // A caller that stopped waiting takes no answer.
        let _ = answer.send(ran);
    }

    async fn ran(self) -> Result<Ran, Failed> {
        let process = Arc::new(self.processes.spawn(self.options).await.map_err(|_| Failed::Unavailable)?);
        let guard = Stopped(self.processes.clone(), Some(Arc::clone(&process)));
        process.close_stdin().await;
        let read = async {
            let stdout = collect(process.take_stdout().ok_or(Failed::Unavailable)?).await?;
            Ok((stdout, process.wait().await.ok_or(Failed::Unavailable)?))
        };
        let ended = tokio::select! {
            ended = tokio::time::timeout(self.hard, read) => ended.unwrap_or(Err(Failed::TimedOut)),
            () = self.cut.cancelled() => Err(Failed::Unavailable),
        };
        // A cut, also one that comes while the stop is gentle, kills at once.
        guard.stop(&self.cut).await;
        if process.start_failure().is_some() {
            return Err(Failed::Unavailable);
        }
        let (stdout, exit) = ended?;
        // Ended by a signal: what it says it exited with means nothing.
        let code = exit.code.ok_or(Failed::Unavailable)?;
        Ok(Ran { stdout, stderr: process.stderr_ring().tail(), code })
    }
}

/// Stops the process group, also when the call that started it is dropped.
struct Stopped(ProcessHost, Option<Arc<Process>>);

impl Stopped {
    async fn stop(mut self, cut: &CancellationToken) {
        if let Some(process) = &self.1 {
            process.stop(cut).await;
            self.1 = None;
        }
    }
}

impl Drop for Stopped {
    fn drop(&mut self) {
        if let Some(process) = self.1.take() {
            self.0.stop_detached(process);
        }
    }
}

/// The whole of stdout, within the cap.
async fn collect(mut lines: LineReader<OutputPipe>) -> Result<Vec<u8>, Failed> {
    let mut out = Vec::new();
    loop {
        match lines.read_line().await {
            Ok(mut line) if out.len() + line.len() < OUTPUT_LIMIT => {
                // Room first, so that no copy of a token is left behind by growing.
                out.reserve(line.len() + 1);
                out.extend_from_slice(&line);
                out.push(b'\n');
                line.zeroize();
            }
            Ok(_) | Err(ReadError::TooLarge) => return Err(Failed::TooLarge),
            Err(ReadError::End) => return Ok(out),
            Err(_) => return Err(Failed::Unavailable),
        }
    }
}

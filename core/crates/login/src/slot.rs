//! One running login and the task that follows it to its end.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};
use fugue_platform::redact::Secret;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::port::{LoginControl, LoginVendor};
use crate::progress::{LoginState, Progress};
use crate::service::Shared;

/// Bytes of the relayed prompt; a line that would pass it is dropped.
const PROMPT_LIMIT: usize = 4 * 1024;

pub(crate) struct Slot {
    pub(crate) id: String,
    pub(crate) vendor: String,
    pub(crate) principal: String,
    pub(crate) accepts_code: bool,
    pub(crate) needs_terminal: bool,
    pub(crate) cancel: CancellationToken,
    /// Cancelled once the login is over and its slot is free.
    pub(crate) done: CancellationToken,
    pub(crate) held: Mutex<Held>,
}

#[derive(Default)]
pub(crate) struct Held {
    pub(crate) control: Option<Arc<dyn LoginControl>>,
    prompt: String,
}

impl Slot {
    pub(crate) fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Appends one line; false when it did not fit, and then nothing is published for it.
    fn append(&self, line: &Secret<String>) -> bool {
        let line = line.reveal();
        let mut held = self.held();
        let separator = usize::from(!held.prompt.is_empty());
        if held.prompt.len() + separator + line.len() > PROMPT_LIMIT {
            return false;
        }
        if separator == 1 {
            held.prompt.push('\n');
        }
        held.prompt.push_str(line);
        true
    }

    pub(crate) fn progress(&self, state: LoginState) -> Progress {
        Progress { vendor: self.vendor.clone(), login_id: self.id.clone(), state, prompt: self.held().prompt.clone() }
    }

    /// The snapshot's view of a login that may still run; `None` until its process started.
    pub(crate) fn running(&self) -> Option<Progress> {
        let held = self.held();
        held.control.as_ref()?;
        let state = if held.prompt.is_empty() { LoginState::Started } else { LoginState::Waiting };
        Some(Progress { vendor: self.vendor.clone(), login_id: self.id.clone(), state, prompt: held.prompt.clone() })
    }
}

/// How the wait on a running login ended.
enum End {
    Exit(Option<i32>),
    Stop(LoginState),
    Shutdown,
}

/// Relays the CLI's lines and waits for the first of: the exit with every line read, the timeout,
/// a cancel, the host's shutdown.
async fn wait(shared: &Shared, slot: &Slot, control: &dyn LoginControl, mut lines: mpsc::Receiver<Secret<String>>) -> End {
    let timeout = tokio::time::sleep(shared.config.timeout);
    tokio::pin!(timeout);
    let timed_out = if slot.needs_terminal { LoginState::NeedsTerminal } else { LoginState::TimedOut };
    let (mut open, mut exit) = (true, None);
    let exited = control.exit();
    tokio::pin!(exited);
    loop {
        if let (false, Some(code)) = (open, exit) {
            return End::Exit(code);
        }
        tokio::select! {
            biased;
            () = shared.shutdown.cancelled() => return End::Shutdown,
            () = slot.cancel.cancelled() => return End::Stop(LoginState::Cancelled),
            () = &mut timeout => return End::Stop(timed_out),
            line = lines.recv(), if open => match line {
                Some(line) => {
                    if slot.append(&line) {
                        shared.announce(&slot.progress(LoginState::Waiting));
                    }
                }
                None => open = false,
            },
            code = &mut exited, if exit.is_none() => exit = Some(code),
        }
    }
}

/// Stops the tree and waits for the process, both within the cancel limit. The host's shutdown
/// kills it at once: its deadline is shorter than the graceful steps.
async fn stop(shared: &Shared, control: &dyn LoginControl) {
    let stopped = tokio::time::timeout(shared.config.stop_limit, async {
        let stopped = control.stop(&shared.shutdown).await;
        control.exit().await;
        stopped
    });
    let failed = match stopped.await {
        Ok(stopped) => stopped.err(),
        Err(elapsed) => Some(Error::wrap(Code::DeadlineExceeded, "stop a login process", elapsed)),
    };
    if let Some(error) = failed {
        (shared.report)(&error);
    }
}

/// Follows a started login to its end, frees the slot and then publishes how it ended. The
/// host's shutdown stops the process and publishes nothing.
pub(crate) async fn follow(
    shared: Arc<Shared>,
    slot: Arc<Slot>,
    vendor: Arc<dyn LoginVendor>,
    control: Arc<dyn LoginControl>,
    lines: mpsc::Receiver<Secret<String>>,
) {
    let state = match wait(&shared, &slot, control.as_ref(), lines).await {
        // An exit code alone is never success.
        End::Exit(Some(0)) => {
            // Awaited also at shutdown, which ends the check.
            let logged_in = vendor.logged_in(&shared.shutdown).await;
            let outcome = if logged_in { LoginState::Succeeded } else { LoginState::Failed };
            (!shared.shutdown.is_cancelled()).then_some(outcome)
        }
        End::Exit(_) => Some(LoginState::Failed),
        End::Stop(state) => {
            stop(&shared, control.as_ref()).await;
            Some(state)
        }
        End::Shutdown => {
            stop(&shared, control.as_ref()).await;
            None
        }
    };
    // Free first: a client that reacts to the outcome with another login finds the slot free.
    let _order = shared.ordered();
    shared.release(&slot);
    if let Some(state) = state {
        shared.announce(&slot.progress(state));
    }
}

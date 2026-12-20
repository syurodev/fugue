//! The app's side of starting the host (FUG-398, one for all windows in FUG-430): it runs `fugue_native::start_in_background` once at launch (and
//! again on Retry), follows its one answer on the UI thread, and keeps the result for the state screens. Once a
//! host that this app started answers, the link is told to connect without waiting for its next poll.

use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use fugue_native::{default_data_dir, start_in_background, Outcome, StartError};
use fugue_store::{LinkState, SessionStore};
use gpui::{Context, Entity, Subscription, Task};

const POLL: Duration = Duration::from_millis(100);
/// Waits before starting a host that was lost: 1 s, 2 s, 5 s, then 10 s, reset once the link is up.
const RESTART_DELAYS: [Duration; 4] = [Duration::from_secs(1), Duration::from_secs(2), Duration::from_secs(5), Duration::from_secs(10)];

/// The wait before restart number `n` (0-based), capped at the last delay.
pub(crate) fn restart_delay(n: usize) -> Duration {
    RESTART_DELAYS[n.min(RESTART_DELAYS.len() - 1)]
}

/// Where the start stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartState {
    /// Not started by this app (the demo).
    Idle,
    Starting,
    /// A trusted host answered, started by this app or not.
    Ready,
    Failed(StartError),
}

/// The one starter of the host for the whole app: windows come and go, the host and its restart backoff do not.
pub struct HostStart {
    store: Entity<SessionStore>,
    state: StartState,
    start_task: Option<Task<()>>,
    /// A restart after the host was lost, waiting out its backoff.
    restart_task: Option<Task<()>>,
    restarts: usize,
    _link: Subscription,
}

impl HostStart {
    pub fn new(store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        let link = cx.observe(&store, |this, _, cx| this.watch_link(cx));
        Self { store, state: StartState::Idle, start_task: None, restart_task: None, restarts: 0, _link: link }
    }

    pub fn state(&self) -> &StartState {
        &self.state
    }

    /// Starts the host if none runs. The answer arrives on the UI thread.
    pub(crate) fn begin_start(&mut self, cx: &mut Context<Self>) {
        self.restart_task = None;
        let data_dir = match default_data_dir() {
            Ok(dir) => dir,
            Err(err) => {
                self.state = StartState::Failed(err);
                cx.notify();
                return;
            }
        };
        let answer = start_in_background(data_dir);
        self.state = StartState::Starting;
        self.start_task = Some(cx.spawn(async move |this, cx| {
            let outcome: Outcome = loop {
                match answer.try_recv() {
                    Ok(outcome) => break outcome,
                    Err(TryRecvError::Empty) => cx.background_executor().timer(POLL).await,
                    Err(TryRecvError::Disconnected) => break Err(StartError::Spawn("the start thread ended".into())),
                }
            };
            this.update(cx, |this, cx| this.finish_start(outcome, cx)).ok();
        }));
        cx.notify();
    }

    /// Retry: start the host again after a failed start, else connect again.
    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, StartState::Failed(_)) || matches!(self.store.read(cx).link(), LinkState::NotRunning) {
            self.begin_start(cx);
        } else {
            self.store.update(cx, |store, cx| store.retry(cx));
        }
    }

    /// The link moved: once it is up the backoff resets; when it falls to NotRunning after a host was ready (the host
    /// died), start it again after the backoff, as `dialWithAutostart` does in the Electron app.
    fn watch_link(&mut self, cx: &mut Context<Self>) {
        let link = self.store.read(cx).link().clone();
        match link {
            LinkState::Connected { .. } => {
                self.restarts = 0;
                self.restart_task = None;
            }
            LinkState::NotRunning if self.state == StartState::Ready && self.restart_task.is_none() => {
                let delay = restart_delay(self.restarts);
                self.restarts += 1;
                self.restart_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |this, cx| {
                        this.restart_task = None;
                        if matches!(this.store.read(cx).link(), LinkState::NotRunning) {
                            this.begin_start(cx);
                        }
                    })
                    .ok();
                }));
            }
            _ => {}
        }
    }

    fn finish_start(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        match outcome {
            Ok(started) => {
                self.state = StartState::Ready;
                if started.spawned || !matches!(self.store.read(cx).link(), LinkState::Connected { .. }) {
                    self.store.update(cx, |store, cx| store.retry(cx));
                }
            }
            Err(err) => self.state = StartState::Failed(err),
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restart_backoff_grows_and_is_capped() {
        let secs: Vec<u64> = (0..6).map(|n| restart_delay(n).as_secs()).collect();
        assert_eq!(secs, vec![1, 2, 5, 10, 10, 10]);
    }
}

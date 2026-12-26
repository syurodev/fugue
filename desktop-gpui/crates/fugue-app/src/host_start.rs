//! The app's side of starting the host (FUG-398, one for all windows in FUG-430): it runs `fugue_native::start_in_background` once at launch (and
//! again on Retry), follows its one answer on the UI thread, and keeps the result for the state screens. Once a
//! host that this app started answers, the link is told to connect without waiting for its next poll.
//!
//! A host that dies is started again (FUG-662), a few times with a growing wait, and never one that was stopped on
//! purpose: it takes its `host.json` with it, while a host that died leaves it behind.

use std::rc::Rc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use fugue_native::{default_data_dir, start_in_background, Outcome, StartError};
use fugue_store::{host_file_left, LinkState, Recovery, SessionStore};
use gpui::{Context, Entity, Subscription, Task};

const POLL: Duration = Duration::from_millis(100);

/// What the starter asks of this computer. The tests answer for it.
#[derive(Clone)]
pub(crate) struct Computer {
    /// Starts the host of the data directory if none runs; the one answer comes on the channel.
    pub(crate) start: Rc<dyn Fn() -> Result<Receiver<Outcome>, StartError>>,
    /// Whether that host died, rather than stopped or never ran.
    pub(crate) host_died: Rc<dyn Fn() -> bool>,
}

impl Computer {
    fn real() -> Self {
        Self {
            start: Rc::new(|| default_data_dir().map(start_in_background)),
            host_died: Rc::new(|| default_data_dir().is_ok_and(|dir| host_file_left(&dir))),
        }
    }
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

/// The one starter of the host for the whole app: windows come and go, the host and its restart count do not.
pub struct HostStart {
    store: Entity<SessionStore>,
    state: StartState,
    start_task: Option<Task<()>>,
    /// A restart after the host was lost, waiting out its backoff.
    restart_task: Option<Task<()>>,
    recovery: Recovery,
    computer: Computer,
    _link: Subscription,
}

impl HostStart {
    pub fn new(store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        Self::on(Computer::real(), store, cx)
    }

    pub(crate) fn on(computer: Computer, store: Entity<SessionStore>, cx: &mut Context<Self>) -> Self {
        let link = cx.observe(&store, |this, _, cx| this.watch_link(cx));
        let recovery = Recovery::default();
        Self { store, state: StartState::Idle, start_task: None, restart_task: None, recovery, computer, _link: link }
    }

    /// The start as the screens show it: a restart that waits out its backoff is already a start under way.
    pub fn state(&self) -> StartState {
        if self.restart_task.is_some() {
            StartState::Starting
        } else {
            self.state.clone()
        }
    }

    /// Starts the host if none runs. The answer arrives on the UI thread.
    pub(crate) fn begin_start(&mut self, cx: &mut Context<Self>) {
        self.restart_task = None;
        let answer = match (self.computer.start)() {
            Ok(answer) => answer,
            Err(err) => {
                self.state = StartState::Failed(err);
                cx.notify();
                return;
            }
        };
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
        self.recovery.reset();
        if matches!(self.state, StartState::Failed(_)) || matches!(self.store.read(cx).link(), LinkState::NotRunning) {
            self.begin_start(cx);
        } else {
            self.store.update(cx, |store, cx| store.retry(cx));
        }
    }

    /// The link moved: when it falls to NotRunning after a host was ready and that host died, start it again after a
    /// wait, as `dialWithAutostart` does in the Electron app. A version mismatch, an untrusted host and a failed
    /// start are other states, so none of them leads here.
    fn watch_link(&mut self, cx: &mut Context<Self>) {
        let link = self.store.read(cx).link().clone();
        match link {
            LinkState::Connected { .. } => {
                self.recovery.up(cx.background_executor().now());
                self.restart_task = None;
                // A host that answers settles a start that failed: it came up late, or another process started it.
                if matches!(self.state, StartState::Failed(_)) {
                    self.state = StartState::Ready;
                    cx.notify();
                }
            }
            LinkState::NotRunning if self.state == StartState::Ready && self.restart_task.is_none() && (self.computer.host_died)() => {
                let Some(delay) = self.recovery.next_try(cx.background_executor().now()) else { return };
                self.restart_task = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    this.update(cx, |this, cx| {
                        this.restart_task = None;
                        // The screen showed a start: it has to change also when none follows.
                        cx.notify();
                        // Asked again: during the wait it may have come back, or been stopped on purpose.
                        if matches!(this.store.read(cx).link(), LinkState::NotRunning) && (this.computer.host_died)() {
                            this.begin_start(cx);
                        }
                    })
                    .ok();
                }));
                cx.notify();
            }
            _ => {}
        }
    }

    fn finish_start(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        let connected = matches!(self.store.read(cx).link(), LinkState::Connected { .. });
        match outcome {
            Ok(started) => {
                self.state = StartState::Ready;
                if started.spawned || !connected {
                    self.store.update(cx, |store, cx| store.retry(cx));
                }
            }
            // The link already reached a host: there is no failure to show.
            Err(_) if connected => self.state = StartState::Ready,
            Err(err) => self.state = StartState::Failed(err),
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "host_start_tests.rs"]
mod tests;

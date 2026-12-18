//! The app's side of starting the host (FUG-398): it runs `fugue_native::start_in_background` once at launch (and
//! again on Retry), follows its one answer on the UI thread, and keeps the result for the state screens. Once a
//! host that this app started answers, the link is told to connect without waiting for its next poll.

use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use fugue_native::{default_data_dir, start_in_background, Outcome, StartError};
use gpui::Context;

use crate::frame::AppFrame;

const POLL: Duration = Duration::from_millis(100);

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

impl AppFrame {
    /// Starts the host if none runs. The answer arrives on the UI thread.
    pub(crate) fn begin_start(&mut self, cx: &mut Context<Self>) {
        let data_dir = match default_data_dir() {
            Ok(dir) => dir,
            Err(err) => {
                self.start = StartState::Failed(err);
                cx.notify();
                return;
            }
        };
        let answer = start_in_background(data_dir);
        self.start = StartState::Starting;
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

    fn finish_start(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        match outcome {
            Ok(started) => {
                self.start = StartState::Ready;
                if started.spawned {
                    self.store.update(cx, |store, cx| store.retry(cx));
                }
            }
            Err(err) => self.start = StartState::Failed(err),
        }
        cx.notify();
    }
}

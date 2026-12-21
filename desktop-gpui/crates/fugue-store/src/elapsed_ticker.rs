//! The clock of one running compaction's timer (FUG-551): a small model that reads the time once a second and
//! notifies only its own observers, so a tick repaints one label and not the transcript. It stops after an hour
//! (the last value stays) and ends with the label that owns it: dropping the model drops the task.

use std::time::Duration;

use gpui::{Context, Task};

use crate::clock::Clock;
use crate::message_actions::{elapsed_label, keeps_ticking, TICK_MS};

pub struct ElapsedTicker {
    started_ms: i64,
    updated_ms: i64,
    now_ms: i64,
    task: Option<Task<()>>,
}

impl ElapsedTicker {
    pub fn new(started_ms: i64, updated_ms: i64, cx: &mut Context<Self>) -> Self {
        let mut this = Self { started_ms, updated_ms, now_ms: Clock::system().now_ms, task: None };
        this.run(cx);
        this
    }

    /// The host moved the row's times: the label follows, and the ticking starts again if it had stopped.
    pub fn set(&mut self, started_ms: i64, updated_ms: i64, cx: &mut Context<Self>) {
        if (self.started_ms, self.updated_ms) == (started_ms, updated_ms) {
            return;
        }
        (self.started_ms, self.updated_ms) = (started_ms, updated_ms);
        self.now_ms = Clock::system().now_ms;
        if self.task.is_none() {
            self.run(cx);
        }
        cx.notify();
    }

    pub fn label(&self) -> Option<String> {
        elapsed_label(self.now_ms, self.started_ms, self.updated_ms)
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if !keeps_ticking(self.now_ms, self.started_ms, self.updated_ms) {
            self.task = None;
            return;
        }
        self.task = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(TICK_MS)).await;
            let more = this.update(cx, |t, cx| {
                t.now_ms = Clock::system().now_ms;
                cx.notify();
                keeps_ticking(t.now_ms, t.started_ms, t.updated_ms)
            });
            if !more.unwrap_or(false) {
                this.update(cx, |t, _| t.task = None).ok();
                break;
            }
        }));
    }
}

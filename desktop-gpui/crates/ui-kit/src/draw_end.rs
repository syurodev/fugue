//! Something done after a draw: what is asked for while the window draws runs once the thread is free again.

use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};

use gpui::{App, Global};

#[derive(Default)]
struct Signal {
    asked: bool,
    waiting: Option<Waker>,
}

/// Asks for the thing to be done; it can be asked from a callback that has no context.
#[derive(Clone, Default)]
pub(crate) struct DrawEnd(Arc<Mutex<Signal>>);

impl Global for DrawEnd {}

impl DrawEnd {
    /// The one handle of the app. `done` runs on the UI thread, after the task that asked.
    pub(crate) fn watch(cx: &mut App, done: impl Fn() + 'static) -> Self {
        if let Some(held) = cx.try_global::<Self>() {
            return held.clone();
        }
        let end = Self::default();
        let signal = end.0.clone();
        cx.spawn(async move |_| loop {
            poll_fn(|task| {
                let mut signal = signal.lock().unwrap_or_else(PoisonError::into_inner);
                if std::mem::take(&mut signal.asked) {
                    return Poll::Ready(());
                }
                signal.waiting = Some(task.waker().clone());
                Poll::Pending
            })
            .await;
            done();
        })
        .detach();
        cx.set_global(end.clone());
        end
    }

    pub(crate) fn ask(&self) {
        let mut signal = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        signal.asked = true;
        if let Some(waker) = signal.waiting.take() {
            waker.wake();
        }
    }
}

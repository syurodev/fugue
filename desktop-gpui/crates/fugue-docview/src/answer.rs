//! One answer from a thread to a future, with no runtime: what a thread that reads a document sends its result by.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};

use futures_util::task::AtomicWaker;

struct Shared<T> {
    /// Set once: the value, or `None` for a sender that went without one.
    value: Mutex<Option<Option<T>>>,
    waker: AtomicWaker,
    /// The waiting side wants no answer any more.
    given_up: AtomicBool,
}

/// The sending side. Dropped without `send`, it answers `None`.
pub struct Answer<T>(Arc<Shared<T>>);

/// The waiting side.
pub struct Answered<T>(Arc<Shared<T>>);

pub fn answer<T>() -> (Answer<T>, Answered<T>) {
    let shared = Arc::new(Shared { value: Mutex::new(None), waker: AtomicWaker::new(), given_up: AtomicBool::new(false) });
    (Answer(shared.clone()), Answered(shared))
}

impl<T> Answer<T> {
    /// Whether the waiting side has given up, for work to stop between its steps.
    pub fn given_up(&self) -> bool {
        self.0.given_up.load(Ordering::Relaxed)
    }

    pub fn send(self, value: T) {
        *self.0.value.lock().unwrap_or_else(PoisonError::into_inner) = Some(Some(value));
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        self.0.value.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(None);
        self.0.waker.wake();
    }
}

impl<T> Answered<T> {
    /// Says that the answer is waited for no longer. One still comes, so that its thread is seen to end.
    pub fn give_up(&self) {
        self.0.given_up.store(true, Ordering::Relaxed);
    }

    /// The answer, when it is there.
    pub fn taken(&self) -> Option<Option<T>> {
        self.0.value.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl<T> Future for Answered<T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.0.waker.register(cx.waker());
        self.taken().map_or(Poll::Pending, Poll::Ready)
    }
}

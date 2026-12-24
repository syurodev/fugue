//! Keeps the value of a supervised task's panic off stderr. Rust's panic hook runs before the
//! panic is caught and prints the value, which may hold a secret, so the first supervised task
//! wraps the hook: a panic inside a supervised task prints its name and source location only,
//! and every other panic reaches the previous hook.

use std::cell::Cell;
use std::future::Future;
use std::io::Write;
use std::panic;
use std::pin::Pin;
use std::sync::Once;
use std::task::{Context, Poll};

thread_local! {
    static INSIDE: Cell<Option<&'static str>> = const { Cell::new(None) };
}

static HOOK: Once = Once::new();

fn install() {
    HOOK.call_once(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| match INSIDE.get() {
            Some(name) => {
                let location = info.location().map(ToString::to_string).unwrap_or_default();
                // A closed stderr leaves nothing to report to.
                let _ = writeln!(std::io::stderr(), "task {name} panicked at {location}");
            }
            None => previous(info),
        }));
    });
}

/// Marks the thread for as long as it lives.
struct Mark(Option<&'static str>);

impl Mark {
    fn set(name: &'static str) -> Self {
        Self(INSIDE.replace(Some(name)))
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        INSIDE.set(self.0);
    }
}

/// A future whose polls and drop are marked as supervised.
pub(super) struct Quiet<F> {
    name: &'static str,
    inner: Option<Pin<Box<F>>>,
}

impl<F> Quiet<F> {
    pub(super) fn new(name: &'static str, inner: F) -> Self {
        install();
        Self { name, inner: Some(Box::pin(inner)) }
    }
}

impl<F: Future> Future for Quiet<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let _mark = Mark::set(self.name);
        match self.inner.as_mut() {
            Some(inner) => inner.as_mut().poll(cx),
            None => Poll::Pending,
        }
    }
}

impl<F> Drop for Quiet<F> {
    fn drop(&mut self) {
        let _mark = Mark::set(self.name);
        self.inner = None;
    }
}

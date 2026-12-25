//! The parent's read end of a child output stream. A stop can close it under a reader.

use std::io;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

use tokio::io::{AsyncRead, ReadBuf};
use tokio_util::sync::CancellationToken;

type Source = Box<dyn AsyncRead + Send + Unpin>;

struct State {
    source: Option<Source>,
    closed: bool,
    waker: Option<Waker>,
}

struct Shared {
    state: Mutex<State>,
    ended: CancellationToken,
}

/// One end of the pipe. Clones read and close the same descriptor.
#[derive(Clone)]
pub struct OutputPipe(Arc<Shared>);

impl OutputPipe {
    pub(crate) fn new(source: impl AsyncRead + Send + Unpin + 'static) -> Self {
        let state = State { source: Some(Box::new(source)), closed: false, waker: None };
        Self(Arc::new(Shared { state: Mutex::new(state), ended: CancellationToken::new() }))
    }

    /// Cancelled once the stream reached its end or failed.
    pub(crate) fn ended(&self) -> &CancellationToken {
        &self.0.ended
    }

    /// Closes the descriptor; a pending and every later read fails.
    pub(crate) fn close(&self) {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.source = None;
        state.closed = true;
        let waker = state.waker.take();
        drop(state);
        self.0.ended.cancel();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl AsyncRead for OutputPipe {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let mut state = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "the host closed the pipe")));
        }
        let Some(source) = state.source.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let before = buf.filled().len();
        let polled = Pin::new(source).poll_read(cx, buf);
        match &polled {
            Poll::Pending => state.waker = Some(cx.waker().clone()),
            Poll::Ready(Ok(())) if buf.filled().len() > before => {}
            Poll::Ready(_) => {
                state.source = None;
                self.0.ended.cancel();
            }
        }
        polled
    }
}

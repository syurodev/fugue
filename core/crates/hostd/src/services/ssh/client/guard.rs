//! A stream that fails once it is called off, or once a write is not taken. The library runs a
//! connection in a task of its own, which neither a deadline nor a dropped caller reaches: a server
//! that stops answering during the handshake would keep it and its socket for ever. And while that
//! task waits in a write it sends no keepalive and sees none missed, so a server that stops reading
//! would keep it too. Failing the stream ends it.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use super::KEEPALIVE_INTERVAL;

/// A write of which nothing is taken for this long ends the connection: about what the keepalives
/// give a server that stops answering.
const WRITE_STALL: Duration = KEEPALIVE_INTERVAL.saturating_mul(3);

pub(super) struct Guarded<S> {
    inner: S,
    stop: Pin<Box<WaitForCancellationFutureOwned>>,
    stopped: bool,
    /// Runs while a write waits.
    stalled: Option<Pin<Box<Sleep>>>,
}

impl<S> Guarded<S> {
    pub(super) fn new(inner: S, stop: CancellationToken) -> Self {
        Self { inner, stop: Box::pin(stop.cancelled_owned()), stopped: false, stalled: None }
    }

    /// The error of a stopped stream, or `None` with the task registered to be woken by the stop.
    fn stopped(&mut self, cx: &mut Context<'_>) -> Option<io::Error> {
        // A finished future must not be polled again.
        self.stopped = self.stopped || self.stop.as_mut().poll(cx).is_ready();
        self.stopped.then(|| io::ErrorKind::ConnectionAborted.into())
    }

    /// What a write gave, or an error once writes have waited for [`WRITE_STALL`] without one that
    /// went through.
    fn within<T>(&mut self, cx: &mut Context<'_>, written: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        if written.is_ready() {
            self.stalled = None;
            return written;
        }
        let stalled = self.stalled.get_or_insert_with(|| Box::pin(tokio::time::sleep(WRITE_STALL)));
        if stalled.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        // The stream is of no further use.
        (self.stopped, self.stalled) = (true, None);
        Poll::Ready(Err(io::ErrorKind::TimedOut.into()))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Guarded<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => Pin::new(&mut self.inner).poll_read(cx, buf),
        }
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Guarded<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let written = Pin::new(&mut self.inner).poll_write(cx, data);
                self.within(cx, written)
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let flushed = Pin::new(&mut self.inner).poll_flush(cx);
                self.within(cx, flushed)
            }
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let shut = Pin::new(&mut self.inner).poll_shutdown(cx);
                self.within(cx, shut)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::time::Instant;
    use tokio_util::sync::CancellationToken;

    use super::{Guarded, WRITE_STALL};

    #[tokio::test(start_paused = true)]
    async fn a_write_that_nobody_takes_ends_the_stream() {
        let (near, _far) = tokio::io::duplex(8);
        let mut guarded = Guarded::new(near, CancellationToken::new());
        guarded.write_all(&[0; 8]).await.unwrap();
        let began = Instant::now();
        let error = guarded.write_all(&[0; 8]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::TimedOut);
        assert!(began.elapsed() >= WRITE_STALL);
        assert!(guarded.write_all(&[0; 1]).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_write_that_is_taken_slowly_goes_on() {
        let (near, mut far) = tokio::io::duplex(1);
        let mut guarded = Guarded::new(near, CancellationToken::new());
        let reader = tokio::spawn(async move {
            for _ in 0..4 {
                tokio::time::sleep(WRITE_STALL / 4 * 3).await;
                far.read_exact(&mut [0]).await.unwrap();
            }
            far
        });
        guarded.write_all(&[0; 5]).await.unwrap();
        reader.await.unwrap();
    }
}

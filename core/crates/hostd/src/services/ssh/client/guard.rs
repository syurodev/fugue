//! A stream that fails once it is called off, or once a write is not taken. The library runs a
//! connection in a task of its own, which neither a deadline nor a dropped caller reaches: a server
//! that stops answering during the handshake would keep it and its socket for ever. And while that
//! task waits in a write it sends no keepalive and sees none missed, so a server that stops reading
//! would keep it too. Failing the stream ends it.
//!
//! A write that waits is not yet one that is not taken: Linux calls a socket writable again only
//! once a third of its buffer is free, which a peer that reads slowly but steadily can take longer
//! than the limit to make. So a waiting write is offered to the transport from time to time, which
//! takes bytes as soon as the peer has acknowledged some.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use russh::client::Msg;
use russh::ChannelStream;
use rustix::io::Errno;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::{Instant, Sleep};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use super::KEEPALIVE_INTERVAL;

/// A write of which nothing is taken for this long ends the connection: about what the keepalives
/// give a server that stops answering.
const WRITE_STALL: Duration = KEEPALIVE_INTERVAL.saturating_mul(3);
/// How often within that time a waiting write is offered to the transport.
const OFFERS: u32 = 18;

/// A transport that can be offered bytes although it has not said that it is writable.
pub(super) trait Offer {
    /// How much of `data` it takes now; none where it cannot be asked.
    fn offer(&self, _data: &[u8]) -> io::Result<usize> {
        Ok(0)
    }
}

impl Offer for TcpStream {
    fn offer(&self, data: &[u8]) -> io::Result<usize> {
        // On the descriptor itself: the runtime does not try while it holds the socket full.
        match rustix::io::write(self, data) {
            Ok(taken) => Ok(taken),
            Err(Errno::AGAIN | Errno::INTR) => Ok(0),
            Err(error) => Err(error.into()),
        }
    }
}

/// Through a jump: the channel is writable at each window update of the jump's server, and the
/// socket under it is the jump's own, guarded there.
impl Offer for ChannelStream<Msg> {}

impl<T: Offer + ?Sized> Offer for Box<T> {
    fn offer(&self, data: &[u8]) -> io::Result<usize> {
        (**self).offer(data)
    }
}

/// A write that waits.
struct Stall {
    since: Instant,
    next: Pin<Box<Sleep>>,
}

pub(super) struct Guarded<S> {
    inner: S,
    stop: Pin<Box<WaitForCancellationFutureOwned>>,
    stopped: bool,
    limit: Duration,
    stalled: Option<Stall>,
}

impl<S> Guarded<S> {
    pub(super) fn new(inner: S, stop: CancellationToken) -> Self {
        Self { inner, stop: Box::pin(stop.cancelled_owned()), stopped: false, limit: WRITE_STALL, stalled: None }
    }

    /// The error of a stopped stream, or `None` with the task registered to be woken by the stop.
    fn stopped(&mut self, cx: &mut Context<'_>) -> Option<io::Error> {
        // A finished future must not be polled again.
        self.stopped = self.stopped || self.stop.as_mut().poll(cx).is_ready();
        self.stopped.then(|| io::ErrorKind::ConnectionAborted.into())
    }

    /// What a write gave, or what `offer` got the transport to take while it waited, or an error
    /// once nothing was taken for [`WRITE_STALL`].
    fn within<T>(
        &mut self,
        cx: &mut Context<'_>,
        written: Poll<io::Result<T>>,
        offer: impl Fn(&S) -> io::Result<Option<T>>,
    ) -> Poll<io::Result<T>> {
        if written.is_ready() {
            self.stalled = None;
            return written;
        }
        let every = self.limit / OFFERS;
        let stall = self.stalled.get_or_insert_with(|| Stall { since: Instant::now(), next: Box::pin(tokio::time::sleep(every)) });
        while stall.next.as_mut().poll(cx).is_ready() {
            if let Some(taken) = offer(&self.inner).transpose() {
                self.stalled = None;
                return Poll::Ready(taken);
            }
            if stall.since.elapsed() >= self.limit {
                // The stream is of no further use.
                (self.stopped, self.stalled) = (true, None);
                return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
            }
            stall.next.as_mut().reset(Instant::now() + every);
        }
        Poll::Pending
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

impl<S: AsyncWrite + Offer + Unpin> AsyncWrite for Guarded<S> {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let written = Pin::new(&mut self.inner).poll_write(cx, data);
                self.within(cx, written, |inner| inner.offer(data).map(|taken| (taken > 0).then_some(taken)))
            }
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let flushed = Pin::new(&mut self.inner).poll_flush(cx);
                self.within(cx, flushed, |_| Ok(None))
            }
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.stopped(cx) {
            Some(error) => Poll::Ready(Err(error)),
            None => {
                let shut = Pin::new(&mut self.inner).poll_shutdown(cx);
                self.within(cx, shut, |_| Ok(None))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, ErrorKind};
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::task::{Context, Poll};
    #[cfg(target_os = "linux")]
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};
    use tokio::net::{TcpSocket, TcpStream};
    use tokio::time::Instant;
    use tokio_util::sync::CancellationToken;

    #[cfg(target_os = "linux")]
    use super::OFFERS;
    use super::{Guarded, Offer, WRITE_STALL};

    impl Offer for DuplexStream {}

    /// Two ends of a connection on loopback. The far one holds little, so that each read of it
    /// acknowledges what was sent.
    async fn loopback() -> (TcpStream, TcpStream) {
        let listener = TcpSocket::new_v4().unwrap();
        listener.set_recv_buffer_size(128 * 1024).unwrap();
        listener.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let listener = listener.listen(1).unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).await.unwrap();
        (near, listener.accept().await.unwrap().0)
    }

    /// Writes until the stream fails.
    async fn write_on(mut guarded: Guarded<TcpStream>) -> ErrorKind {
        let data = vec![0; 64 * 1024];
        loop {
            if let Err(error) = guarded.write_all(&data).await {
                return error.kind();
            }
        }
    }

    /// A transport that never says it is writable: only an offer gets bytes into it, as many as
    /// the peer has made room for.
    struct Unsaid(Arc<AtomicUsize>);

    impl AsyncWrite for Unsaid {
        fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<io::Result<usize>> {
            Poll::Pending
        }

        fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    impl Offer for Unsaid {
        fn offer(&self, data: &[u8]) -> io::Result<usize> {
            Ok(self.0.swap(0, Ordering::SeqCst).min(data.len()))
        }
    }

    #[tokio::test(start_paused = true)]
    async fn what_an_offer_gets_in_keeps_a_peer_that_reads_slowly() {
        let room = Arc::new(AtomicUsize::new(0));
        let mut guarded = Guarded::new(Unsaid(Arc::clone(&room)), CancellationToken::new());
        // Room for one byte three times within each limit.
        tokio::spawn(async move {
            for _ in 0..12 {
                tokio::time::sleep(WRITE_STALL / 3).await;
                room.store(1, Ordering::SeqCst);
            }
        });
        let began = Instant::now();
        guarded.write_all(&[0; 12]).await.unwrap();
        assert!(began.elapsed() >= WRITE_STALL * 3);
    }

    /// The same on a real socket, on Linux only: its premise is Linux's (a socket is writable
    /// again only once a third of its buffer is free), and it gives the kernel 20 ms of real time
    /// to acknowledge a read, which macOS, delaying its acknowledgements for longer, does not keep.
    ///
    /// The clock is paused and moved by the test alone, so that load cannot stretch what the guard
    /// counts. Three reads fall into each limit, together far less than the third of the send
    /// buffer that makes Linux call the socket writable again: without the offer nothing is taken
    /// within the first limit and the writer ends.
    #[cfg(target_os = "linux")]
    #[tokio::test(start_paused = true)]
    async fn a_peer_that_reads_slowly_but_steadily_is_kept() {
        let (near, far) = loopback().await;
        let writer = tokio::spawn(write_on(Guarded::new(near, CancellationToken::new())));
        // Read without the runtime, which would move the paused clock while it waits.
        let mut far = far.into_std().unwrap();
        far.set_nonblocking(false).unwrap();
        far.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut chunk = vec![0; 64 * 1024];
        for _ in 0..12 {
            for _ in 0..OFFERS / 3 {
                tokio::time::advance(WRITE_STALL / OFFERS + Duration::from_millis(1)).await;
                tokio::task::yield_now().await;
            }
            assert!(!writer.is_finished(), "a peer that reads was given up");
            std::io::Read::read_exact(&mut far, &mut chunk).unwrap();
            // Real time for the kernel to acknowledge and to send on: none of the guard's passes.
            std::thread::sleep(Duration::from_millis(20));
        }
        writer.abort();
    }

    /// On the paused clock too: it moves only when nothing else can happen.
    #[tokio::test(start_paused = true)]
    async fn a_peer_that_reads_nothing_is_given_up() {
        let (near, _far) = loopback().await;
        let writer = write_on(Guarded::new(near, CancellationToken::new()));
        let ended = tokio::time::timeout(WRITE_STALL * 100, writer).await;
        assert_eq!(ended.unwrap(), ErrorKind::TimedOut);
    }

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

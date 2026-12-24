//! A response body that yields no new data while its last data is still waiting to be written.
//!
//! hyper's HTTP/2 pipe polls the next frame before the stream has capacity and parks it, so without
//! this a peer that reads nothing holds two encoded messages per stream. The bytes handed to hyper
//! are counted until hyper drops them; no copy is made.

use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{ready, Context, Poll};

use futures::task::AtomicWaker;
use hyper::body::{Body, Bytes, Frame, SizeHint};

use crate::budget::Charge;
use crate::connection::STREAM_SEND_BUFFER_BYTES;

/// Counts a request from its arrival until its response is fully handed to the socket.
pub(crate) struct InFlight {
    requests: Arc<AtomicUsize>,
    _held: Arc<Charge>,
}

impl InFlight {
    pub(crate) fn new(requests: &Arc<AtomicUsize>, held: Arc<Charge>) -> Self {
        requests.fetch_add(1, Ordering::AcqRel);
        Self { requests: Arc::clone(requests), _held: held }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.requests.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Shared by a body and the chunks it has yielded; the request is in flight while either lives.
struct Queued {
    bytes: AtomicUsize,
    waker: AtomicWaker,
    _request: InFlight,
}

struct Chunk {
    data: Bytes,
    queued: Arc<Queued>,
}

impl AsRef<[u8]> for Chunk {
    fn as_ref(&self) -> &[u8] {
        &self.data
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        self.queued.bytes.fetch_sub(self.data.len(), Ordering::AcqRel);
        self.queued.waker.wake();
    }
}

pub(crate) struct Paced<B> {
    inner: B,
    queued: Arc<Queued>,
}

impl<B> Paced<B> {
    pub(crate) fn new(inner: B, request: InFlight) -> Self {
        Self { inner, queued: Arc::new(Queued { bytes: AtomicUsize::new(0), waker: AtomicWaker::new(), _request: request }) }
    }
}

impl<B: Body<Data = Bytes> + Unpin> Body for Paced<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, B::Error>>> {
        let full = |queued: &Queued| queued.bytes.load(Ordering::Acquire) >= STREAM_SEND_BUFFER_BYTES;
        if full(&self.queued) {
            self.queued.waker.register(cx.waker());
            // Checked again: the last chunk may have been dropped before the waker was in place.
            if full(&self.queued) {
                return Poll::Pending;
            }
        }
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(cx));
        Poll::Ready(frame.map(|result| {
            result.map(|frame| match frame.into_data() {
                Ok(data) if !data.is_empty() => {
                    self.queued.bytes.fetch_add(data.len(), Ordering::AcqRel);
                    Frame::data(Bytes::from_owner(Chunk { data, queued: Arc::clone(&self.queued) }))
                }
                Ok(data) => Frame::data(data),
                Err(other) => other,
            })
        }))
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::FutureExt;

    /// Endless frames of `STREAM_SEND_BUFFER_BYTES`.
    struct Endless;

    impl Body for Endless {
        type Data = Bytes;
        type Error = std::convert::Infallible;

        fn poll_frame(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            Poll::Ready(Some(Ok(Frame::data(Bytes::from(vec![0; STREAM_SEND_BUFFER_BYTES])))))
        }
    }

    fn charge() -> Arc<Charge> {
        Charge::new(&crate::budget::Budget::new(0), &hyper::Uri::from_static("/"), &hyper::HeaderMap::new())
    }

    fn next(body: &mut Paced<Endless>) -> Option<Bytes> {
        let frame = std::future::poll_fn(|cx| Pin::new(&mut *body).poll_frame(cx)).now_or_never()??;
        frame.unwrap().into_data().ok()
    }

    #[test]
    fn yields_nothing_more_until_the_queued_data_is_dropped() {
        let requests = Arc::new(AtomicUsize::new(0));
        let mut body = Paced::new(Endless, InFlight::new(&requests, charge()));
        let first = next(&mut body).unwrap();
        assert!(next(&mut body).is_none(), "a second chunk while the first is unwritten");
        drop(first);
        let second = next(&mut body).unwrap();
        drop(body);
        assert_eq!(requests.load(Ordering::Acquire), 1, "the request is in flight while a chunk is unwritten");
        drop(second);
        assert_eq!(requests.load(Ordering::Acquire), 0);
    }
}

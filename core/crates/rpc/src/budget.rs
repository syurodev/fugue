//! One bound on the request bytes held for all connections together.
//!
//! The per-message limit, the stream cap and the connection cap multiply to gigabytes, all of it
//! reachable before any lease. So every request is charged for its head and body until its
//! response is written, and one that would take the total past the budget fails to read.
//!
//! The count is of bytes as sent. What a handler makes of them, decompressed or decoded, is not
//! counted and can be far larger.

use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{ready, Context, Poll};

use futures::FutureExt;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use hyper::http::{HeaderMap, Uri};

/// What each request holds without being charged: an ordinary Host API call stays under it, so it
/// is served however full the budget is.
const FREE_REQUEST_BYTES: usize = 2 << 10;

pub(crate) struct Budget {
    used: AtomicUsize,
    max: usize,
}

impl Budget {
    pub(crate) fn new(max: usize) -> Arc<Self> {
        Arc::new(Self { used: AtomicUsize::new(0), max })
    }
}

/// The bytes one request holds; given back when dropped.
pub(crate) struct Charge {
    budget: Arc<Budget>,
    held: AtomicUsize,
}

const fn charged(held: usize) -> usize {
    held.saturating_sub(FREE_REQUEST_BYTES)
}

impl Charge {
    /// Charges the request head.
    pub(crate) fn new(budget: &Arc<Budget>, uri: &Uri, headers: &HeaderMap) -> Arc<Self> {
        // 32 bytes of bookkeeping a field, as HTTP/2 counts a header list.
        let head = headers.iter().map(|(name, value)| name.as_str().len() + value.len() + 32).sum::<usize>() + uri.path().len();
        // The head is already in memory: it counts whether or not it fits.
        budget.used.fetch_add(charged(head), Ordering::AcqRel);
        Arc::new(Self { budget: Arc::clone(budget), held: AtomicUsize::new(head) })
    }

    /// Records `bytes` more and says whether they fit. A request that does not fit is refused, so
    /// it gives back all it holds at once: kept until it is dropped, it would fail the others too.
    /// Only the request's body adds, one frame at a time.
    fn add(&self, bytes: usize) -> bool {
        let held = self.held.load(Ordering::Acquire);
        let extra = charged(held + bytes) - charged(held);
        let fits = |used: usize| used.checked_add(extra).filter(|&total| extra == 0 || total <= self.budget.max);
        if self.budget.used.try_update(Ordering::AcqRel, Ordering::Acquire, fits).is_err() {
            self.release();
            return false;
        }
        self.held.store(held + bytes, Ordering::Release);
        true
    }

    fn release(&self) {
        self.budget.used.fetch_sub(charged(self.held.swap(0, Ordering::AcqRel)), Ordering::AcqRel);
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.release();
    }
}

/// `connectrpc` answers `resource_exhausted` to this error and `internal` to every other, and only
/// `http_body_util` can make one.
fn over_budget() -> Option<LengthLimitError> {
    let refused = Limited::new(Full::new(Bytes::from_static(b"x")), 0).collect().now_or_never()?.err()?;
    refused.downcast::<LengthLimitError>().ok().map(|error| *error)
}

/// A request body charged against the [`Budget`] as it is read. A body that cannot be read for any
/// other reason fails the same way: its peer is gone and reads no answer.
pub(crate) struct Budgeted<B> {
    inner: B,
    charge: Arc<Charge>,
}

impl<B> Budgeted<B> {
    pub(crate) fn new(inner: B, charge: Arc<Charge>) -> Self {
        Self { inner, charge }
    }
}

impl<B: Body<Data = Bytes> + Unpin> Body for Budgeted<B> {
    type Data = Bytes;
    type Error = LengthLimitError;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, LengthLimitError>>> {
        let frame = ready!(Pin::new(&mut self.inner).poll_frame(cx));
        Poll::Ready(match frame {
            None => None,
            Some(Ok(frame)) if self.charge.add(frame.data_ref().map_or(0, Bytes::len)) => Some(Ok(frame)),
            Some(_) => over_budget().map(Err),
        })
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

    #[test]
    fn charges_past_the_free_part_and_gives_it_back() {
        let budget = Budget::new(1000);
        let charge = Charge::new(&budget, &Uri::from_static("/"), &HeaderMap::new());
        assert!(charge.add(FREE_REQUEST_BYTES - 1));
        assert_eq!(budget.used.load(Ordering::Acquire), 0);
        assert!(charge.add(1000));
        assert!(!charge.add(1), "past the budget");
        drop(charge);
        assert_eq!(budget.used.load(Ordering::Acquire), 0);
        assert!(over_budget().is_some());
    }

    #[test]
    fn a_refused_request_gives_back_everything_at_once() {
        let budget = Budget::new(1000);
        let head = || Charge::new(&budget, &Uri::from_static("/"), &HeaderMap::new());
        let (first, second) = (head(), head());
        assert!(first.add(FREE_REQUEST_BYTES + 700));
        let kept = budget.used.load(Ordering::Acquire);
        assert!(second.add(FREE_REQUEST_BYTES + 200));
        assert!(!second.add(500), "past the budget");
        // Still alive, as a refused request is until its answer is written.
        assert_eq!(budget.used.load(Ordering::Acquire), kept);
        drop((first, second));
        assert_eq!(budget.used.load(Ordering::Acquire), 0);
    }
}

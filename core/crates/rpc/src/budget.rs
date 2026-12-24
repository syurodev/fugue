//! One bound on the request bytes held for all connections together.
//!
//! The per-message limit, the stream cap and the connection cap multiply to gigabytes, all of it
//! reachable before any lease. So every request is charged for its head and body until its
//! response is written, and one that would take the total past the budget fails to read.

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
        let charge = Arc::new(Self { budget: Arc::clone(budget), held: AtomicUsize::new(0) });
        charge.add(head);
        charge
    }

    /// Records `bytes` more and says whether the total is still within the budget.
    fn add(&self, bytes: usize) -> bool {
        let before = self.held.fetch_add(bytes, Ordering::AcqRel);
        let extra = charged(before + bytes) - charged(before);
        extra == 0 || self.budget.used.fetch_add(extra, Ordering::AcqRel) + extra <= self.budget.max
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.budget.used.fetch_sub(charged(*self.held.get_mut()), Ordering::AcqRel);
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
}

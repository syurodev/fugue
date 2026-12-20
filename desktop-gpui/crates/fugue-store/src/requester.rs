//! Tokens that name who asked the host something (FUG-430). A layout store and a composer store each take one when made; the
//! token travels with their commands and comes back in the answer, so an answer reaches the store that asked and no other
//! (two windows on one workspace, or a window that reuses the id of one that closed).

use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A token no other store of this process holds.
pub(crate) fn next_token() -> u64 {
    NEXT.fetch_add(1, Ordering::Relaxed)
}

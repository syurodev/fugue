//! Whether the vendor has closed the input, seen without reading it: the reader needs this while it may
//! not take another line.

use std::os::fd::{AsFd, OwnedFd};

use tokio::io::unix::AsyncFd;
use tokio::io::Interest;

/// `None` when the input cannot be watched (a file): its end is then found by reading it.
pub struct Hangup(Option<AsyncFd<OwnedFd>>);

impl Hangup {
    /// Watches the process's standard input, a pipe or a socket.
    pub fn stdin() -> Self {
        let fd = std::io::stdin().as_fd().try_clone_to_owned();
        // Deprecated because the descriptor could be swapped under the registration; an owned one that is
        // never touched again cannot.
        #[expect(deprecated, reason = "the replacement is an unsafe fn, and the owned descriptor is never swapped")]
        let watched = fd.and_then(AsyncFd::new);
        Self(watched.ok())
    }

    /// Resolves once the other end is closed, however much is still unread.
    pub async fn wait(&self) {
        if let Some(fd) = &self.0 {
            while let Ok(mut ready) = fd.ready(Interest::READABLE).await {
                if ready.ready().is_read_closed() {
                    return;
                }
                // Unread bytes, not the end: wait for the next event.
                ready.clear_ready();
            }
        }
        std::future::pending::<()>().await;
    }
}

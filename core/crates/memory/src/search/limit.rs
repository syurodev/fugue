//! One search may hold the database thread, which every caller shares, for a limited time. SQLite
//! is asked between its steps whether to go on; the question is set and removed inside one queued
//! call, so it never reaches a statement of another caller, and it ends a search whose caller is
//! gone as well.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fugue_platform::errcode::Code;
use fugue_storage::rusqlite::Connection;

use crate::error::{coded, Failure};

/// Steps of SQLite's machine between two looks at the time.
const STEPS: i32 = 100;

/// The connection while its statements are being watched. Dropped, also by a panic, it stops.
struct Watched<'a>(&'a mut Connection);

impl Drop for Watched<'_> {
    fn drop(&mut self) {
        // It can only fail for a connection this process does not own.
        let _ = self.0.progress_handler(0, None::<fn() -> bool>);
    }
}

/// Runs `work` and stops its statements once `most` has passed. Stopped work is
/// `deadline_exceeded`, whatever it returned.
pub(super) fn within<T>(conn: &mut Connection, most: Duration, work: impl FnOnce(&Connection) -> Result<T, Failure>) -> Result<T, Failure> {
    let expired = Arc::new(AtomicBool::new(false));
    let (flag, started) = (Arc::clone(&expired), Instant::now());
    let watch = move || {
        let over = started.elapsed() >= most;
        flag.fetch_or(over, Ordering::Relaxed);
        over
    };
    let watched = Watched(conn);
    watched.0.progress_handler(STEPS, Some(watch))?;
    let done = work(watched.0);
    drop(watched);
    if expired.load(Ordering::Relaxed) {
        return Err(coded(Code::DeadlineExceeded, "workspace memory search took too long; search for fewer or rarer words"));
    }
    done
}

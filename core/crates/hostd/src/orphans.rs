//! What a host that adopts orphans does around its daemon (FUG-655).

use std::sync::Arc;

use crate::config::LogLevel;
use crate::log::HostLogger;

/// Runs `daemon` only if the host adopts: without that, what a vendor detaches would be a client
/// like any other.
pub(crate) fn only_adopting(
    adopt: impl FnOnce() -> std::io::Result<()>,
    daemon: impl FnOnce() -> Result<u8, String>,
) -> Result<u8, String> {
    adopt().map_err(|err| format!("adopt the orphans of vendor processes: {err}"))?;
    daemon()
}

/// Runs `kill` when it is dropped, also by an early return, and says when that could not finish.
pub(crate) struct AtEnd<F: Fn() -> bool>(Arc<HostLogger>, F);

pub(crate) fn at_end<F: Fn() -> bool>(logger: Arc<HostLogger>, kill: F) -> AtEnd<F> {
    AtEnd(logger, kill)
}

impl<F: Fn() -> bool> Drop for AtEnd<F> {
    fn drop(&mut self) {
        if !(self.1)() {
            self.0.log(LogLevel::Warn, "not all of what vendors left running was killed");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io;
    use std::sync::Arc;

    use super::{at_end, only_adopting};
    use crate::config::LogLevel;
    use crate::log::HostLogger;

    #[test]
    fn a_host_that_cannot_adopt_does_not_start() {
        let ran = Cell::new(false);
        let daemon = || {
            ran.set(true);
            Ok(0)
        };
        let outcome = only_adopting(|| Err(io::ErrorKind::Unsupported.into()), daemon);
        assert!(outcome.unwrap_err().starts_with("adopt the orphans") && !ran.get());
        assert_eq!(only_adopting(|| Ok(()), daemon), Ok(0));
    }

    #[test]
    fn what_a_vendor_left_is_killed_also_when_the_daemon_fails() {
        let killed = Cell::new(0);
        let failing = || -> Result<(), ()> {
            let _left = at_end(Arc::new(HostLogger::stderr(LogLevel::Error)), || {
                killed.set(killed.get() + 1);
                true
            });
            Err(())
        };
        assert_eq!((failing(), killed.get()), (Err(()), 1));
    }
}

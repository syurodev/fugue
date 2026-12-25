//! The backoff on failed unlock attempts. It lives in the vault, so that no caller can attempt
//! around it; like the Go host's it does not survive a restart.

use std::error::Error as StdError;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use fugue_platform::clock::Clock;
use fugue_platform::errcode::{Code, Error};

const FREE_ATTEMPTS: u32 = 3;
const BASE_DELAY: Duration = Duration::from_secs(2);
const MAX_DELAY: Duration = Duration::from_secs(60);

/// The cause of a `vault.rate_limited` error.
#[derive(Debug)]
struct RetryAfter(u64);

impl std::fmt::Display for RetryAfter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "retry in {} s", self.0)
    }
}

impl StdError for RetryAfter {}

pub(crate) fn rate_limited(seconds: u64) -> Error {
    Error::wrap(Code::VaultRateLimited, "too many failed vault unlock attempts; wait before retrying", RetryAfter(seconds))
}

/// The whole seconds to wait before the next attempt, when `err` is the vault's rate limit.
pub fn retry_after_seconds(err: &Error) -> Option<u64> {
    err.source()?.downcast_ref::<RetryAfter>().map(|retry| retry.0)
}

#[derive(Default)]
struct Failures {
    count: u32,
    /// When the block began and how long it lasts.
    block: Option<(SystemTime, Duration)>,
}

pub(crate) struct Throttle {
    clock: Arc<dyn Clock>,
    failures: Mutex<Failures>,
}

impl Throttle {
    pub(crate) fn new(clock: Arc<dyn Clock>) -> Self {
        Self { clock, failures: Mutex::default() }
    }

    fn failures(&self) -> MutexGuard<'_, Failures> {
        self.failures.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The seconds left of the current block, rounded up; 0 when attempts are allowed. A wall
    /// clock set back restarts the block instead of stretching it.
    pub(crate) fn retry_after(&self) -> u64 {
        let mut failures = self.failures();
        // Read under the lock: an older reading would look like a clock set back.
        let now = self.clock.now();
        let Some((since, delay)) = failures.block else { return 0 };
        let elapsed = now.duration_since(since).unwrap_or_else(|_| {
            failures.block = Some((now, delay));
            Duration::ZERO
        });
        let left = delay.saturating_sub(elapsed);
        left.as_secs() + u64::from(left.subsec_nanos() > 0)
    }

    pub(crate) fn record_failure(&self) {
        let mut failures = self.failures();
        let now = self.clock.now();
        failures.count = failures.count.saturating_add(1);
        if failures.count < FREE_ATTEMPTS {
            return;
        }
        let shift = (failures.count - FREE_ATTEMPTS).min(10);
        failures.block = Some((now, (BASE_DELAY * (1 << shift)).min(MAX_DELAY)));
    }

    pub(crate) fn reset(&self) {
        *self.failures() = Failures::default();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{OnceLock, Weak};

    use super::*;

    /// Notes whether the failures were locked each time it was read.
    #[derive(Default)]
    struct Watching {
        throttle: OnceLock<Weak<Throttle>>,
        locked: Mutex<Vec<bool>>,
    }

    impl Clock for Watching {
        fn now(&self) -> SystemTime {
            if let Some(throttle) = self.throttle.get().and_then(Weak::upgrade) {
                self.locked.lock().unwrap().push(throttle.failures.try_lock().is_err());
            }
            SystemTime::UNIX_EPOCH
        }
    }

    #[test]
    fn the_clock_is_read_with_the_failures_held() {
        let clock = Arc::new(Watching::default());
        let throttle = Arc::new(Throttle::new(clock.clone()));
        assert!(clock.throttle.set(Arc::downgrade(&throttle)).is_ok());
        throttle.record_failure();
        throttle.retry_after();
        assert_eq!(*clock.locked.lock().unwrap(), [true, true]);
    }
}

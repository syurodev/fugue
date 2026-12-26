//! Starting the host and waiting for it, ported from `desktop/src/main/hostLifecycle.ts`: probe; if no trusted host
//! answers, start one and poll (50 ms, doubling to 100 ms) for up to 10 s, or for as long as `Deps::deadline`
//! gives a host that still runs; map the exit of a host that ended
//! before it served (8: data directory in use, 9: store unsupported, anything else non-zero). Exit 8 is given ten
//! polls to settle, because a second host loses the lock only while the first is still writing its socket.
//! The machine comes in through `Deps`, so the loop is tested without a process or a clock.

use std::time::Duration;

use fugue_hostlink::LinkError;

use super::error::{Refusal, StartError};

pub const STARTUP_DEADLINE: Duration = Duration::from_secs(10);
/// The Rust host copies the database before its first start on a data directory, and a large one on a busy
/// disk takes minutes.
pub const RUST_STARTUP_DEADLINE: Duration = Duration::from_secs(600);
pub const EXIT_DATA_DIR_IN_USE: i32 = 8;
pub const EXIT_STORE_UNSUPPORTED: i32 = 9;
const EXIT_SETTLE_POLLS: u32 = 10;
const INITIAL_POLL: Duration = Duration::from_millis(50);
const MAX_POLL: Duration = Duration::from_millis(100);

/// A host process that was started. `exit_code` is `Some` once it ended (a signal counts as 1).
pub trait Child {
    fn exit_code(&mut self) -> Option<i32>;
}

pub trait Deps {
    /// `Ok` when a trusted host answers; `NotRunning` when none does; any other error is fatal.
    fn probe(&mut self) -> Result<(), LinkError>;
    /// Vets the binary, opens the log, resolves PATH and starts `fugue serve --app-idle-grace`.
    fn launch(&mut self) -> Result<Box<dyn Child>, StartError>;
    /// How long the started host may take to answer while it runs.
    fn deadline(&self) -> Duration {
        STARTUP_DEADLINE
    }
    fn elapsed(&mut self) -> Duration;
    fn sleep(&mut self, d: Duration);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Started {
    /// False when a host was already running.
    pub spawned: bool,
}

fn fatal(err: LinkError) -> StartError {
    match err {
        LinkError::Untrusted(reason) => StartError::Untrusted(reason.describe().to_owned()),
        other => StartError::Untrusted(other.to_string()),
    }
}

/// Makes sure a trusted host answers in the data directory.
pub fn ensure_host(deps: &mut dyn Deps) -> Result<Started, StartError> {
    match deps.probe() {
        Ok(()) => return Ok(Started { spawned: false }),
        Err(LinkError::NotRunning) => {}
        Err(other) => return Err(fatal(other)),
    }
    let mut child = deps.launch()?;
    let mut poll = INITIAL_POLL;
    let mut exit_polls = 0u32;
    loop {
        match deps.probe() {
            Ok(()) => return Ok(Started { spawned: true }),
            Err(LinkError::NotRunning) => {}
            Err(other) => return Err(fatal(other)),
        }
        let exit = child.exit_code();
        if let Some(code) = exit {
            exit_polls += 1;
            match code {
                EXIT_STORE_UNSUPPORTED => return Err(StartError::Refused(Refusal::StoreUnsupported)),
                EXIT_DATA_DIR_IN_USE if exit_polls >= EXIT_SETTLE_POLLS => return Err(StartError::Refused(Refusal::DataDirInUse)),
                0 | EXIT_DATA_DIR_IN_USE => {}
                other if exit_polls >= EXIT_SETTLE_POLLS => return Err(StartError::Refused(Refusal::Exited(other))),
                _ => {}
            }
        }
        // A host that ended with a code is refused above within ten polls; one that ended with 0 is waited for
        // no longer than any start.
        let limit = if exit == Some(0) { STARTUP_DEADLINE } else { deps.deadline() };
        let remaining = limit.saturating_sub(deps.elapsed());
        if remaining.is_zero() {
            return Err(StartError::Timeout);
        }
        deps.sleep(poll.min(remaining));
        poll = MAX_POLL.min(poll * 2);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use super::*;

    struct Exit(Option<i32>, u32);
    impl Child for Exit {
        fn exit_code(&mut self) -> Option<i32> {
            // The first `self.1` looks find it running.
            let running = self.1 > 0;
            self.1 = self.1.saturating_sub(1);
            self.0.filter(|_| !running)
        }
    }

    struct Fake {
        probes: VecDeque<Result<(), LinkError>>,
        launched: u32,
        exit: Option<i32>,
        launch_error: Option<StartError>,
        now: Duration,
        deadline: Duration,
        /// The host ends with `exit` only from this time on.
        ends_at: Duration,
    }

    impl Fake {
        fn new(probes: Vec<Result<(), LinkError>>) -> Self {
            let (now, ends_at, deadline) = (Duration::ZERO, Duration::ZERO, STARTUP_DEADLINE);
            Self { probes: probes.into(), launched: 0, exit: None, launch_error: None, now, deadline, ends_at }
        }
    }

    impl Deps for Fake {
        fn probe(&mut self) -> Result<(), LinkError> {
            self.probes.pop_front().unwrap_or(Err(LinkError::NotRunning))
        }
        fn launch(&mut self) -> Result<Box<dyn Child>, StartError> {
            self.launched += 1;
            match self.launch_error.clone() {
                Some(err) => Err(err),
                // One look each 100 ms.
                None => Ok(Box::new(Exit(self.exit, u32::try_from(self.ends_at.as_millis() / 100).unwrap()))),
            }
        }
        fn deadline(&self) -> Duration {
            self.deadline
        }
        fn elapsed(&mut self) -> Duration {
            self.now
        }
        fn sleep(&mut self, d: Duration) {
            self.now += d;
        }
    }

    #[test]
    fn a_running_host_is_not_started_again() {
        let mut fake = Fake::new(vec![Ok(())]);
        assert_eq!(ensure_host(&mut fake), Ok(Started { spawned: false }));
        assert_eq!(fake.launched, 0);
    }

    #[test]
    fn a_missing_host_is_started_and_waited_for() {
        let mut fake = Fake::new(vec![Err(LinkError::NotRunning), Err(LinkError::NotRunning), Err(LinkError::NotRunning), Ok(())]);
        assert_eq!(ensure_host(&mut fake), Ok(Started { spawned: true }));
        assert_eq!(fake.launched, 1);
        assert_eq!(fake.now, Duration::from_millis(150), "50 ms, then 100 ms");
    }

    #[test]
    fn an_untrusted_host_is_never_started_over() {
        let mut fake = Fake::new(vec![Err(LinkError::Untrusted(fugue_hostlink::UntrustedReason::Symlink))]);
        assert!(matches!(ensure_host(&mut fake), Err(StartError::Untrusted(_))));
        assert_eq!(fake.launched, 0);
    }

    #[test]
    fn exit_9_is_the_unsupported_store_at_once() {
        let mut fake = Fake::new(vec![]);
        fake.exit = Some(9);
        assert_eq!(ensure_host(&mut fake), Err(StartError::Refused(Refusal::StoreUnsupported)));
        assert!(fake.now < Duration::from_millis(200));
    }

    #[test]
    fn exit_8_settles_for_ten_polls_before_it_is_refused() {
        let mut fake = Fake::new(vec![]);
        fake.exit = Some(8);
        assert_eq!(ensure_host(&mut fake), Err(StartError::Refused(Refusal::DataDirInUse)));
        assert!(fake.now >= Duration::from_millis(500), "{:?}", fake.now);
    }

    #[test]
    fn exit_8_that_ends_in_a_ready_host_is_a_success() {
        let mut probes: Vec<_> = (0..4).map(|_| Err(LinkError::NotRunning)).collect();
        probes.push(Ok(()));
        let mut fake = Fake::new(probes);
        fake.exit = Some(8);
        assert_eq!(ensure_host(&mut fake), Ok(Started { spawned: true }));
    }

    #[test]
    fn another_non_zero_exit_is_reported_with_its_code() {
        let mut fake = Fake::new(vec![]);
        fake.exit = Some(3);
        assert_eq!(ensure_host(&mut fake), Err(StartError::Refused(Refusal::Exited(3))));
    }

    #[test]
    fn a_host_that_never_answers_times_out_after_ten_seconds() {
        let mut fake = Fake::new(vec![]);
        assert_eq!(ensure_host(&mut fake), Err(StartError::Timeout));
        assert_eq!(fake.now, STARTUP_DEADLINE);
    }

    #[test]
    fn a_host_that_exited_zero_still_times_out_not_refused() {
        let mut fake = Fake::new(vec![]);
        fake.exit = Some(0);
        assert_eq!(ensure_host(&mut fake), Err(StartError::Timeout));
    }

    #[test]
    fn a_host_given_longer_is_waited_for_while_it_runs() {
        let mut probes: Vec<_> = (0..400).map(|_| Err(LinkError::NotRunning)).collect();
        probes.push(Ok(()));
        let mut fake = Fake::new(probes);
        fake.deadline = RUST_STARTUP_DEADLINE;
        assert_eq!(ensure_host(&mut fake), Ok(Started { spawned: true }));
        assert!(fake.now > STARTUP_DEADLINE, "{:?}", fake.now);

        let mut fake = Fake::new(vec![]);
        fake.deadline = RUST_STARTUP_DEADLINE;
        assert_eq!(ensure_host(&mut fake), Err(StartError::Timeout));
        assert_eq!(fake.now, RUST_STARTUP_DEADLINE);
    }

    #[test]
    fn a_host_that_fails_after_a_long_copy_is_refused_at_once() {
        for (code, refusal) in [(1, Refusal::Exited(1)), (8, Refusal::DataDirInUse)] {
            let mut fake = Fake::new(vec![]);
            (fake.deadline, fake.ends_at, fake.exit) = (RUST_STARTUP_DEADLINE, Duration::from_secs(30), Some(code));
            assert_eq!(ensure_host(&mut fake), Err(StartError::Refused(refusal)));
            assert!(fake.now < Duration::from_secs(32), "{:?}", fake.now);
        }
    }

    #[test]
    fn a_host_that_ended_with_0_is_not_given_the_long_wait() {
        let mut fake = Fake::new(vec![]);
        (fake.deadline, fake.exit) = (RUST_STARTUP_DEADLINE, Some(0));
        assert_eq!(ensure_host(&mut fake), Err(StartError::Timeout));
        assert_eq!(fake.now, STARTUP_DEADLINE);
    }

    #[test]
    fn a_launch_failure_passes_through() {
        let mut fake = Fake::new(vec![]);
        fake.launch_error = Some(StartError::UnsafeExecutable("x".into()));
        assert_eq!(ensure_host(&mut fake), Err(StartError::UnsafeExecutable("x".into())));
    }
}

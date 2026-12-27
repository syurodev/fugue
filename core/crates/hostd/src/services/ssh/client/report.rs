//! The progress of one connection attempt: the steps `Test` streams, the warnings, and the step an
//! attempt failed at (ssh.mdx §8). Nothing here holds a host, a path or text a server sent.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fugue_platform::errcode::{Code, Error};

use crate::config::LogLevel;
use crate::log::HostLogger;

/// A key file that group or others can read. A warning never fails an attempt.
pub(crate) const WARNING_KEY_FILE_MODE: &str = "key_file_mode_wider_than_0600";
/// A server with only `ssh-rsa` (SHA-1) host keys.
pub(crate) const WARNING_SHA1_HOST_KEY: &str = "host_key_algorithm_sha1_only";
/// A host key the owner trusted here, where `known_hosts` has another one for the host.
pub(crate) const WARNING_KNOWN_HOSTS_DIFFERS: &str = "host_key_differs_from_known_hosts";
/// An RSA user key that the server accepted with a SHA-1 signature: it did not say that it takes
/// SHA-2.
pub(crate) const WARNING_SHA1_USER_KEY: &str = "user_key_signature_sha1";

/// One stage of a connection attempt, in the order `Test` reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Dns,
    Tcp,
    Handshake,
    HostKey,
    Auth,
    Jump,
    Channel,
}

/// Which server of a jump chain a step ran against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hop {
    Target,
    Jump,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Running,
    Ok,
    Failed,
}

/// One progress report. A failed host key step carries the fingerprints, which are public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepEvent {
    pub(crate) step: Step,
    pub(crate) hop: Hop,
    pub(crate) status: Status,
    pub(crate) code: Option<Code>,
    pub(crate) fingerprint: String,
    pub(crate) known: Vec<String>,
}

/// A failed attempt: the coded error a client sees and where it failed.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) step: Step,
    pub(crate) hop: Hop,
    pub(crate) error: Error,
    /// What the server presented, for the host key errors.
    pub(crate) fingerprint: String,
    /// What is on file for the host, for a changed key.
    pub(crate) known: Vec<String>,
    /// The handshake failed because client and server share no host key algorithm.
    pub(crate) no_host_key_algorithm: bool,
}

impl Failure {
    pub(crate) fn new(step: Step, hop: Hop, code: Code, message: impl Into<String>) -> Self {
        let error = Error::new(code, message);
        Self { step, hop, error, fingerprint: String::new(), known: Vec::new(), no_host_key_algorithm: false }
    }

    /// A step that failed for a reason the server or the network chose. The text is fixed, never
    /// the cause's.
    pub(crate) fn plain(step: Step, hop: Hop, code: Code, timed_out: bool) -> Self {
        match timed_out {
            true => Self::new(step, hop, Code::DeadlineExceeded, "the step timed out"),
            false => Self::new(step, hop, code, "the step failed"),
        }
    }
}

type Sink = Box<dyn Fn(StepEvent) + Send + Sync>;

#[derive(Default)]
struct Seen {
    warnings: Vec<&'static str>,
    running: Option<(Step, Hop)>,
    failed: Option<StepEvent>,
}

/// Where an attempt reports to. Steps come from the caller and from the library's session task.
pub(crate) struct Report {
    sink: Option<Sink>,
    logger: Arc<HostLogger>,
    seen: Mutex<Seen>,
}

impl Report {
    pub(crate) fn new(sink: Option<Sink>, logger: Arc<HostLogger>) -> Self {
        Self { sink, logger, seen: Mutex::default() }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, event: StepEvent) {
        if let Some(sink) = &self.sink {
            sink(event);
        }
    }

    pub(crate) fn step(&self, step: Step, hop: Hop, status: Status) {
        self.seen().running = (status == Status::Running).then_some((step, hop));
        self.send(StepEvent { step, hop, status, code: None, fingerprint: String::new(), known: Vec::new() });
    }

    /// Reports the failed step and gives the failure back.
    pub(crate) fn fail(&self, failure: Failure) -> Failure {
        let event = StepEvent {
            step: failure.step,
            hop: failure.hop,
            status: Status::Failed,
            code: Some(failure.error.code()),
            fingerprint: failure.fingerprint.clone(),
            known: failure.known.clone(),
        };
        let mut seen = self.seen();
        seen.running = None;
        seen.failed = Some(event.clone());
        drop(seen);
        self.send(event);
        failure
    }

    /// Fails the step that was running when the attempt was called off.
    pub(crate) fn cancel(&self) {
        let running = self.seen().running;
        if let Some((step, hop)) = running {
            self.fail(Failure::new(step, hop, Code::Canceled, "the connection was canceled"));
        }
    }

    pub(crate) fn warn(&self, code: &'static str) {
        let mut seen = self.seen();
        if seen.warnings.contains(&code) {
            return;
        }
        seen.warnings.push(code);
        drop(seen);
        self.logger.log(LogLevel::Warn, &format!("ssh connection warning: {code}"));
    }

    pub(crate) fn warnings(&self) -> Vec<&'static str> {
        self.seen().warnings.clone()
    }

    /// The last step that failed.
    pub(crate) fn failed(&self) -> Option<StepEvent> {
        self.seen().failed.clone()
    }
}

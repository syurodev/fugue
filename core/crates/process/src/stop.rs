//! The bounded escalation of vendor-runtime §8: protocol interrupt, `SIGINT`, `SIGTERM`,
//! `SIGKILL` (or `cgroup.kill`), then the output pipes.

use std::sync::atomic::Ordering;
use std::time::Duration;

use fugue_platform::errcode::{Code, Error};
use rustix::io::Errno;
use tokio::time::{sleep, sleep_until, timeout, Instant};
use tokio_util::sync::CancellationToken;

use crate::host::Event;
use crate::process::{Containment, Process};
use crate::proof::{Reason, StopOutcome, StopProof};
use crate::signal::Sig;
use crate::spawn::POLL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    Gone,
    TimedOut,
    Canceled,
}

/// How long a failed interrupt waits to see whether the vendor exited.
const EXIT_GRACE: Duration = Duration::from_millis(100);

/// A refused signal: the pid and the error.
type Refused = Option<(i32, Errno)>;

impl Process {
    /// Stops the tree and reports what was verified. `cancel` cuts the graceful steps short: the
    /// tree is then killed at once. Every step is bounded by [`crate::StopTimeouts`].
    ///
    /// `Proved` is returned only for a verified scope that reads as empty. Every other path ends
    /// `Unknown` with the reason; proof is never taken from a signal or the leader's exit.
    pub async fn stop(&self, cancel: &CancellationToken) -> StopOutcome {
        let _one = self.stopping.lock().await;
        // A scope asked for and not confirmed in time is asked again while the leader's pid
        // still tells it: it holds what the table cannot show.
        let mut late = None;
        if let Containment::Tracked(tracker) = &self.containment {
            late = tracker.asked_scope();
            let _ = tracker.snapshot();
        }
        let mut outcome = StopOutcome { proof: StopProof::unknown(Reason::GroupEmpty), interrupt_error: None, kill_error: None };
        let mut reason = self.escalate(cancel, &mut outcome).await;
        if let Some(scope) = late {
            let _ = scope.kill(0);
        }
        if !self.kill_handed_on().await && reason != Reason::KillFailed {
            reason = Reason::GroupNotEmpty;
        }
        if (self.settle_pipes().await || self.pipe_held.load(Ordering::Acquire))
            && !matches!(reason, Reason::KillFailed | Reason::GroupNotEmpty)
        {
            reason = Reason::PipeHeldOpen;
        }
        self.leader.release_if_empty().await;
        // A tree with survivors stays swept until it is seen empty.
        if let Containment::Tracked(tracker) = &self.containment {
            self.host.0.monitor.release(tracker);
        }
        outcome.proof = self.proof(reason);
        outcome
    }

    /// The orphans of this tree that no read of the table held still long enough to signal.
    async fn kill_handed_on(&self) -> bool {
        let Containment::Tracked(tracker) = &self.containment else { return true };
        let Some(mark) = tracker.mark.get().cloned() else { return true };
        tokio::task::spawn_blocking(move || crate::adopt::kill_marked(&mark)).await.unwrap_or(false)
    }

    fn proof(&self, reason: Reason) -> StopProof {
        let failed = matches!(reason, Reason::GroupNotEmpty | Reason::KillFailed | Reason::PipeHeldOpen);
        if matches!(&self.containment, Containment::Scope(scope) if !failed && scope.is_empty()) {
            return StopProof::proved(reason);
        }
        match self.uncontained {
            Some(uncontained) if reason == Reason::GroupEmpty => StopProof::unknown(uncontained),
            _ => StopProof::unknown(reason),
        }
    }

    fn gone_reason(&self) -> Reason {
        match self.containment {
            Containment::Scope(_) => Reason::CgroupEmpty,
            Containment::Tracked(_) => Reason::GroupEmpty,
        }
    }

    fn tree_gone(&self) -> bool {
        if self.leader.exit().is_none() {
            return false;
        }
        match &self.containment {
            // The scope is the truth: the leader's group number says nothing about it.
            Containment::Scope(scope) => scope.is_empty(),
            Containment::Tracked(tracker) => !tracker.group_survives() && !tracker.has_live_descendants(),
        }
    }

    fn emit(&self, step: &'static str) {
        if let Some(told) = &self.options.on_escalation {
            told(step);
        }
    }

    async fn wait_gone(&self, cancel: Option<&CancellationToken>, limit: Duration) -> Waited {
        let deadline = Instant::now() + limit;
        loop {
            if self.tree_gone() {
                return Waited::Gone;
            }
            // While the leader runs its exit is what to wait for; then the tree is polled.
            let running = self.leader.exit().is_none();
            let next = async {
                if running {
                    if self.leader.wait().await.is_none() {
                        sleep(POLL).await;
                    }
                } else {
                    sleep(POLL).await;
                }
            };
            tokio::select! {
                biased;
                () = async { match cancel { Some(cancel) => cancel.cancelled().await, None => std::future::pending().await } } => {
                    return Waited::Canceled;
                }
                () = sleep_until(deadline) => return if self.tree_gone() { Waited::Gone } else { Waited::TimedOut },
                () = next => {}
            }
        }
    }

    async fn exits_within(&self, limit: Duration) -> bool {
        matches!(timeout(limit, self.leader.wait()).await, Ok(Some(_)))
    }

    /// Tries the protocol interrupt, itself bounded: a child that does not read would hold it.
    async fn interrupt(&self, cancel: &CancellationToken, outcome: &mut StopOutcome) -> bool {
        let Some(interrupt) = &self.options.interrupt else { return false };
        if self.leader.exit().is_some() {
            return false;
        }
        let call = timeout(self.options.timeouts.interrupt, interrupt(self.stdin()));
        outcome.interrupt_error = tokio::select! {
            () = cancel.cancelled() => Some(Error::new(Code::Canceled, "protocol interrupt canceled")),
            // A vendor that exited did what an interrupt asks.
            _ = self.leader.wait() => None,
            result = call => match result {
                Ok(Ok(())) => None,
                // A write fails as the vendor goes, a moment before its exit is seen.
                Ok(Err(_)) if self.exits_within(EXIT_GRACE).await => None,
                Ok(Err(err)) => Some(Error::wrap(err.code(), "protocol interrupt", err)),
                Err(elapsed) => Some(Error::wrap(Code::DeadlineExceeded, "protocol interrupt", elapsed)),
            },
        };
        true
    }

    async fn escalate(&self, cancel: &CancellationToken, outcome: &mut StopOutcome) -> Reason {
        let timeouts = self.options.timeouts;
        if cancel.is_cancelled() {
            return self.kill_tree(Reason::ContextCanceled, outcome).await;
        }
        if self.tree_gone() {
            return self.gone_reason();
        }
        let mut steps: Vec<(&'static str, Option<Sig>, Duration)> = Vec::with_capacity(3);
        if self.interrupt(cancel, outcome).await {
            steps.push(("interrupt", None, timeouts.interrupt));
        }
        steps.push(("sigint", Some(Sig::INT), timeouts.sigint));
        steps.push(("sigterm", Some(Sig::TERM), timeouts.sigterm));
        for (name, signal, limit) in steps {
            self.emit(name);
            // A member the host may not signal does not end the escalation: the later steps
            // reach the others, and cgroup.kill reaches it too.
            if let Some(signal) = signal {
                let refused = self.signal_all(signal, false).await;
                self.warn(name, refused);
            }
            match self.wait_gone(Some(cancel), limit).await {
                Waited::Gone => return self.completed(outcome),
                Waited::Canceled => return self.kill_tree(Reason::ContextCanceled, outcome).await,
                Waited::TimedOut => {}
            }
        }
        let completed = self.completed(outcome);
        self.kill_tree(completed, outcome).await
    }

    fn completed(&self, outcome: &StopOutcome) -> Reason {
        if outcome.interrupt_error.is_some() {
            Reason::InterruptFailed
        } else {
            self.gone_reason()
        }
    }

    /// Signals the group, the leader, the scope members and the tracked descendants.
    async fn signal_all(&self, signal: Sig, kill: bool) -> Refused {
        let pid = self.pid();
        let sent = self.leader.signal(signal).await;
        let mut refused = None;
        for (result, leader) in [(sent.group, false), (sent.leader, true)] {
            if let Err(err) = result {
                if !self.already_gone(err, leader) {
                    refused = Some((pid, err));
                }
            }
        }
        match &self.containment {
            Containment::Scope(scope) => {
                let members = if kill { scope.kill(pid) } else { scope.signal(signal, pid) };
                refused = members.err().or(refused);
            }
            Containment::Tracked(tracker) => refused = tracker.signal(signal).err().or(refused),
        }
        refused
    }

    /// XNU answers "not permitted" when all that is left is a zombie or a process mid exit.
    fn already_gone(&self, err: Errno, leader: bool) -> bool {
        let Containment::Tracked(tracker) = &self.containment else { return false };
        if !cfg!(target_os = "macos") || err != Errno::PERM {
            return false;
        }
        let pid = self.pid();
        tracker.table.scan().is_ok_and(|entries| !entries.iter().any(|entry| if leader { entry.pid == pid } else { entry.pgid == pid }))
    }

    fn warn(&self, step: &'static str, refused: Refused) {
        if let Some((refused_pid, err)) = refused {
            (self.host.0.report)(Event::SignalRefused {
                session_id: self.options.session_id.clone(),
                pid: self.pid(),
                step,
                refused_pid,
                errno: err.raw_os_error(),
            });
        }
    }

    /// Kills the tree and waits a bounded time for it to empty. The wait ignores cancellation: it
    /// is the last step. A refused signal is reported only for a tree not seen empty afterwards.
    async fn kill_tree(&self, gone: Reason, outcome: &mut StopOutcome) -> Reason {
        self.emit("sigkill");
        let refused = self.signal_all(Sig::KILL, true).await;
        self.warn("sigkill", refused);
        if self.wait_gone(None, self.options.timeouts.sigkill).await == Waited::Gone {
            return gone;
        }
        let Some((_, err)) = refused else { return Reason::GroupNotEmpty };
        let cause = std::io::Error::from(err);
        outcome.kill_error = Some(Error::wrap(fugue_platform::errcode::code_of(&cause), "sigkill process group", cause));
        Reason::KillFailed
    }

    /// Waits for stdout and stderr to end. A pipe still open then is closed, and reported: an
    /// untracked process outside the group holds its write end.
    async fn settle_pipes(&self) -> bool {
        let ended = async {
            self.stdout.ended().cancelled().await;
            self.stderr_ended.cancelled().await;
        };
        if timeout(self.options.timeouts.pipes, ended).await.is_ok() {
            return false;
        }
        self.pipe_held.store(true, Ordering::Release);
        if !self.stdout.ended().is_cancelled() {
            self.stdout.close();
        }
        if !self.stderr_ended.is_cancelled() {
            self.stderr.close();
            // The drain task takes the closed pipe as its end.
            if !self.options.stderr_lines {
                let _ = timeout(self.options.timeouts.pipes, self.stderr_ended.cancelled()).await;
            }
        }
        true
    }
}

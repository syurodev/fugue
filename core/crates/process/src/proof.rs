//! The result of stopping or reaping a tree, and the identity a later host start needs.

use fugue_platform::errcode::Error;

/// The serialisable identity of a spawned tree. The Go host records the same three values, so
/// either host may reap what the other spawned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    /// The leader's process id.
    pub pid: i32,
    /// `<boot id>:<start time>` on Linux, `<seconds>.<microseconds>` on macOS.
    pub start_token: String,
    /// The systemd scope unit, empty when the tree was not contained.
    pub scope_unit: String,
}

/// Whether an empty OS container verified the termination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopStatus {
    /// The scope was read as empty, was removed, or the machine booted again.
    Proved,
    /// The tree was signalled and waited on without such a proof.
    Unknown,
}

impl StopStatus {
    /// The stored value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Proved => "proved",
            Self::Unknown => "unknown",
        }
    }
}

/// The fixed reason of a proof. The strings are the Go host's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    CgroupEmpty,
    ProcessUnreadable,
    ScopeRemoved,
    BootChanged,
    ScopeUnavailable,
    ScopeUnverified,
    GroupEmpty,
    GroupNotEmpty,
    ContextCanceled,
    InterruptFailed,
    KillFailed,
    PipeHeldOpen,
    IdentityMismatch,
    /// Only in the Rust host: an uncontained recorded leader is gone, which says nothing about its
    /// descendants.
    LeaderGone,
}

impl Reason {
    /// The stored value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CgroupEmpty => "cgroup_empty",
            Self::ProcessUnreadable => "process_unreadable",
            Self::ScopeRemoved => "scope_removed",
            Self::BootChanged => "boot_changed",
            Self::ScopeUnavailable => "scope_unavailable",
            Self::ScopeUnverified => "scope_unverified",
            Self::GroupEmpty => "group_empty",
            Self::GroupNotEmpty => "group_not_empty",
            Self::ContextCanceled => "context_canceled",
            Self::InterruptFailed => "interrupt_failed",
            Self::KillFailed => "kill_failed",
            Self::PipeHeldOpen => "pipe_held_open",
            Self::IdentityMismatch => "identity_mismatch",
            Self::LeaderGone => "leader_gone",
        }
    }
}

/// The verification outcome of a shutdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StopProof {
    pub status: StopStatus,
    pub reason: Reason,
}

impl StopProof {
    pub(crate) fn proved(reason: Reason) -> Self {
        Self { status: StopStatus::Proved, reason }
    }

    pub(crate) fn unknown(reason: Reason) -> Self {
        Self { status: StopStatus::Unknown, reason }
    }

    /// Whether the whole tree has exited: proved, or the process group and every tracked
    /// descendant were read as gone (FUG-195).
    pub fn tree_confirmed_gone(&self) -> bool {
        self.status == StopStatus::Proved
            || matches!(
                self.reason,
                Reason::GroupEmpty
                | Reason::ScopeUnavailable
                | Reason::ScopeUnverified
                // A stop gives these two only after it saw the tree empty.
                | Reason::InterruptFailed
                | Reason::ContextCanceled
            )
    }
}

/// What [`crate::Process::stop`] found. A proof is given even when something failed.
#[derive(Debug)]
pub struct StopOutcome {
    pub proof: StopProof,
    /// The protocol interrupt failed or did not return in time.
    pub interrupt_error: Option<Error>,
    /// The tree was not seen empty and a signal to it was refused.
    pub kill_error: Option<Error>,
}

impl StopOutcome {
    /// No step reported an error. It says nothing about the tree: ask `proof.tree_confirmed_gone()`.
    pub fn is_clean(&self) -> bool {
        self.interrupt_error.is_none() && self.kill_error.is_none()
    }
}

/// What [`crate::reap`] found.
#[derive(Debug)]
pub struct ReapOutcome {
    pub proof: StopProof,
    pub error: Option<Error>,
    /// With `leader_gone` only: the recorded leader is confirmed gone and no group of its number
    /// has members. This proves nothing about descendants and is not a stored proof; what to do
    /// with it is the caller's decision.
    pub leader_confirmed_gone: bool,
}

impl ReapOutcome {
    /// Whether the recorded tree is confirmed gone. This is the only proof; a `leader_gone`
    /// outcome is not one, and [`ReapOutcome::leader_confirmed_gone`] is there for the caller's
    /// own decision about it.
    pub fn tree_confirmed_gone(&self) -> bool {
        self.error.is_none() && self.proof.tree_confirmed_gone()
    }
}

package process

const (
	// ReasonCgroupEmpty indicates a Linux cgroup v2 scope was verified empty.
	ReasonCgroupEmpty = "cgroup_empty"

	// ReasonProcessUnreadable indicates Reap could not tell whether the recorded
	// process lives, so it signaled nothing.
	ReasonProcessUnreadable = "process_unreadable"

	// ReasonScopeRemoved indicates Reap found no directory for the scope after a
	// complete search and no live process with the recorded identity.
	ReasonScopeRemoved = "scope_removed"

	// ReasonBootChanged indicates the recorded process belongs to an earlier boot.
	ReasonBootChanged = "boot_changed"

	// ReasonScopeUnavailable indicates systemd user scopes or cgroup v2 were unavailable.
	ReasonScopeUnavailable = "scope_unavailable"

	// ReasonScopeUnverified indicates /proc/<pid>/cgroup did not resolve to the expected scope unit.
	ReasonScopeUnverified = "scope_unverified"

	// ReasonGroupEmpty indicates all processes in the process group and tracker have exited.
	ReasonGroupEmpty = "group_empty"

	// ReasonGroupNotEmpty indicates processes survived through SIGKILL.
	ReasonGroupNotEmpty = "group_not_empty"

	// ReasonContextCanceled indicates Stop aborted graceful escalation due to context cancellation.
	ReasonContextCanceled = "context_canceled"

	// ReasonInterruptFailed indicates caller-supplied protocol interrupt returned an error.
	ReasonInterruptFailed = "interrupt_failed"

	// ReasonKillFailed indicates signaling the process group or cgroup failed.
	ReasonKillFailed = "kill_failed"

	// ReasonPipeHeldOpen indicates the tree was gone but stdout or stderr
	// did not reach EOF in time, so an untracked process outside the group
	// still holds a write end. Stop closed the read ends.
	ReasonPipeHeldOpen = "pipe_held_open"

	// ReasonIdentityMismatch indicates Reap refused to signal a PID whose start token did not match.
	ReasonIdentityMismatch = "identity_mismatch"

	// ReasonWindowsUnsupported indicates the platform cannot stop or reap process trees.
	ReasonWindowsUnsupported = "windows_unsupported"
)

// TreeConfirmedGone reports whether a StopProof certifies that the whole
// process tree — leader, process group and tracked descendants — has exited.
// A proved status certifies it through a verified-empty cgroup v2 scope. Stop
// and Reap also verify the group empty without a scope (macOS, uncontained
// Linux) but record those outcomes as StopProofUnknown, because a proved
// status is reserved for an empty or removed cgroup and for an earlier boot;
// the reason then names the verified-empty group. Surviving members, failed kills, held pipes and
// canceled escalations never qualify, so a caller that finds this true may
// treat the process tree as confirmed dead (FUG-195).
func TreeConfirmedGone(proof StopProof) bool {
	if proof.Status == StopProofProved {
		return true
	}
	switch proof.Reason {
	case ReasonGroupEmpty, ReasonScopeUnavailable, ReasonScopeUnverified:
		return true
	default:
		return false
	}
}

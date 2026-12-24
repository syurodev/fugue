//go:build unix

package process

import (
	"context"
	"errors"
	"fmt"
	"syscall"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Reap terminates any leftover processes belonging to a previously recorded
// session Identity after a host restart (vendor-runtime §11, VR-E06).
//
// When id.ScopeUnit is non-empty, Reap validates the "fugue-vendor-" prefix and
// ".scope" suffix, kills the cgroup scope, and returns StopProofProved once the
// cgroup is verified empty—even if the original leader PID has already exited.
// systemd removes an empty scope, so no directory is the normal case for a dead
// tree. It is proved when id.StartToken is from an earlier boot, or when the
// whole user manager subtree was read without error and no live process has the
// recorded PID and start token. Anything less stays unknown.
//
// Both proofs assume Reap runs on the machine, as the user, and in the PID and
// cgroup namespaces that spawned the process. A data directory carried to
// another machine or container reads as an earlier boot or an absent scope.
//
// When id.ScopeUnit is empty, Reap reads the live process's start_token and
// compares it with id.StartToken. If the process is gone or its start_token
// differs (PID reuse), Reap returns ErrIdentityMismatch without signaling
// anything. It never re-runs a vendor command.
func Reap(ctx context.Context, id Identity, opts *ReapOptions) (StopProof, error) {
	if opts == nil || opts.Clock == nil {
		return StopProof{Status: StopProofUnknown, Reason: ReasonIdentityMismatch},
			errcode.New(errcode.InvalidArgument, "reap requires ReapOptions with a non-nil Clock")
	}
	clk := opts.Clock
	cgroupRoot := opts.CgroupRoot
	procRoot := opts.ProcRoot
	if id.ScopeUnit != "" {
		if !isValidScopeUnit(id.ScopeUnit) {
			return StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnverified},
				fmt.Errorf("%w: invalid scope unit %q", ErrIdentityMismatch, id.ScopeUnit)
		}
		return reapPlatform(ctx, id, clk, cgroupRoot, procRoot)
	}
	if id.PID <= 1 || id.StartToken == "" {
		return StopProof{Status: StopProofUnknown, Reason: ReasonIdentityMismatch},
			errcode.Wrap(errcode.InvalidArgument, "reap requires positive pid and start_token", ErrIdentityMismatch)
	}
	return reapPlatform(ctx, id, clk, cgroupRoot, procRoot)
}

func reapContainedScope(ctx context.Context, id Identity, clk clock.Clock, cgroupRoot, procRoot string) (StopProof, error) {
	unitName := id.ScopeUnit
	matches, err := searchScopeDirs(cgroupRoot, procRoot, unitName)
	if len(matches) == 0 {
		if reason := vanishedScopeReason(newProcfsScanner(procRoot), id, err == nil); reason != "" {
			return StopProof{Status: StopProofProved, Reason: reason}, nil
		}
	}
	if err == nil && len(matches) != 1 {
		err = fmt.Errorf("%w: expected 1 scope directory for %q, found %d", ErrIdentityMismatch, unitName, len(matches))
	}
	if err != nil {
		return StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnverified}, err
	}
	scope := &cgroupScope{unitName: unitName, dirPath: matches[0]}
	if scope.isEmpty() {
		return StopProof{Status: StopProofProved, Reason: ReasonCgroupEmpty}, nil
	}
	if err := scope.kill(0); err != nil {
		return StopProof{Status: StopProofUnknown, Reason: ReasonKillFailed},
			fmt.Errorf("reap cgroup %s: %w", unitName, err)
	}
	if !waitPollCondition(context.WithoutCancel(ctx), clk, finalReapTimeout, scope.isEmpty) {
		return StopProof{Status: StopProofUnknown, Reason: ReasonGroupNotEmpty}, nil
	}
	return StopProof{Status: StopProofProved, Reason: ReasonCgroupEmpty}, nil
}

// vanishedScopeReason says why the tree of a scope with no directory is
// confirmed gone, or "" when it is not. searched says the search for the
// directory was complete.
func vanishedScopeReason(source *procfsScanner, id Identity, searched bool) string {
	// Without the current boot id neither proof can be made, and a failed read
	// of it must not pass for a process that does not exist.
	bootID, err := source.readBootID()
	if err != nil || bootID == "" {
		return ""
	}
	// A token that was not spelled by this package matches no live process,
	// which would read as gone while the leader runs.
	recorded, ok := linuxTokenBootID(id.StartToken)
	if !ok {
		return ""
	}
	if recorded != bootID {
		return ReasonBootChanged
	}
	if searched && !stillRuns(source, id.PID, id.StartToken) {
		return ReasonScopeRemoved
	}
	return ""
}

func waitPollCondition(ctx context.Context, clk clock.Clock, timeout time.Duration, check func() bool) bool {
	deadline := clk.NewTimer(timeout)
	defer deadline.Stop()
	for {
		if check() {
			return true
		}
		poll := clk.NewTimer(reapPollInterval)
		select {
		case <-poll.C():
		case <-deadline.C():
			poll.Stop()
			return check()
		case <-ctx.Done():
			poll.Stop()
			return check()
		}
		poll.Stop()
	}
}

func reapByStartToken(ctx context.Context, id Identity, clk clock.Clock, source procTableSource) (StopProof, error) {
	running, err := recordedProcess(source, id.PID, id.StartToken)
	if err != nil {
		// Not an identity mismatch: a caller takes that for a process that is
		// gone.
		return StopProof{Status: StopProofUnknown, Reason: ReasonProcessUnreadable},
			fmt.Errorf("%w: pid %d", errProcUnreadable, id.PID)
	}
	if !running {
		return StopProof{Status: StopProofUnknown, Reason: ReasonIdentityMismatch},
			fmt.Errorf("%w: pid %d start_token mismatch", ErrIdentityMismatch, id.PID)
	}

	tracker := newDescendantTracker(id.PID, id.StartToken, source)
	tracker.snapshot()

	if err := killReapedTree(id.PID, tracker); err != nil {
		return StopProof{Status: StopProofUnknown, Reason: ReasonKillFailed}, err
	}

	gone := waitPollCondition(context.WithoutCancel(ctx), clk, finalReapTimeout, func() bool {
		return isReapedTreeGone(id, source, tracker)
	})
	if !gone {
		return StopProof{Status: StopProofUnknown, Reason: ReasonGroupNotEmpty}, nil
	}
	return StopProof{Status: StopProofUnknown, Reason: ReasonGroupEmpty}, nil
}

func killReapedTree(pid int, tracker *descendantTracker) error {
	var errs []error
	if groupHasMembers(pid) {
		if err := syscall.Kill(-pid, syscall.SIGKILL); err != nil && !errors.Is(err, syscall.ESRCH) {
			errs = append(errs, err)
		}
	}
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil && !errors.Is(err, syscall.ESRCH) {
		errs = append(errs, err)
	}
	if err := tracker.signalTracked(syscall.SIGKILL); err != nil {
		errs = append(errs, err)
	}
	if len(errs) > 0 {
		return fmt.Errorf("kill reaped tree %d: %w", pid, errors.Join(errs...))
	}
	return nil
}

func isReapedTreeGone(id Identity, source procTableSource, tracker *descendantTracker) bool {
	if tok, err := source.startToken(id.PID); err == nil && tok == id.StartToken {
		return false
	}
	return !groupHasMembers(id.PID) && !tracker.hasLiveDescendants()
}

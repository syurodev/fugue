//go:build darwin

package process

import (
	"context"
	"errors"
	"fmt"
	"strconv"

	"golang.org/x/sys/unix"

	"github.com/syurodev/fugue/internal/platform/clock"
)

const (
	// sZomb is the XNU process state for a zombie (bsd/sys/proc.h SZOMB = 5).
	sZomb = 5
	// pWExit is XNU's P_WEXIT in p_flag (bsd/sys/proc.h, 0x00002000): the
	// process is tearing itself down after SIGKILL. Its p_stat is still SRUN
	// until it becomes a zombie, but signals to it fail with EPERM, so it
	// counts as gone for signaling purposes.
	pWExit = 0x00002000
)

// kinfoCanBeSignaled reports whether the process could still receive a
// signal: it exists and is neither a zombie nor mid-exit.
func kinfoCanBeSignaled(kp *unix.KinfoProc) bool {
	return kp.Proc.P_stat != 0 && kp.Proc.P_stat != sZomb && kp.Proc.P_flag&pWExit == 0
}

func prepareSpawnArgv(ctx context.Context, opts *Options) ([]string, string, bool, error) {
	// Test seam: setting CgroupRoot or ProcRoot routes to the Linux containment path on macOS CI.
	if opts != nil && (opts.CgroupRoot != "" || opts.ProcRoot != "") {
		return prepareLinuxSpawnArgv(ctx, opts)
	}
	return opts.Argv, "", false, nil
}

func attachPlatformContainment(
	ctx context.Context,
	p *Process,
	opts *Options,
	unitName string,
	usedSystemd bool,
) error {
	if opts != nil && (opts.CgroupRoot != "" || opts.ProcRoot != "") {
		cgroupRoot, procRoot, _ := resolveContainmentPaths(opts)
		return attachLinuxContainment(ctx, p, cgroupRoot, procRoot, unitName, usedSystemd, opts)
	}
	scanner := sysctlScanner{}
	token, tokErr := scanner.startToken(p.PID())
	if tokErr != nil || token == "" {
		return fmt.Errorf("%w: read process start token: %w", ErrStartFailed, tokErr)
	}
	p.identity = Identity{
		PID:        p.PID(),
		StartToken: token,
		ScopeUnit:  "",
	}
	tracker := newDescendantTracker(p.PID(), token, scanner)
	tracker.stopOnly = opts != nil && opts.StopOnly
	tracker.start(ctx, monitorFor(opts))
	p.tracker = tracker
	return nil
}

func reapPlatform(ctx context.Context, id Identity, clk clock.Clock, cgroupRoot, procRoot string) (StopProof, error) {
	if cgroupRoot != "" || procRoot != "" {
		if cgroupRoot == "" {
			cgroupRoot = defaultCgroupRoot
		}
		if procRoot == "" {
			procRoot = defaultProcRoot
		}
		if id.ScopeUnit != "" {
			return reapContainedScope(ctx, id.ScopeUnit, clk, cgroupRoot, procRoot)
		}
		return reapByStartToken(ctx, id, clk, newProcfsScanner(procRoot))
	}
	if id.ScopeUnit != "" {
		return StopProof{Status: StopProofUnknown, Reason: ReasonScopeUnavailable}, ErrIdentityMismatch
	}
	return reapByStartToken(ctx, id, clk, sysctlScanner{})
}

// sysctlScanner implements procTableSource on macOS using sysctl kern.proc.all
// without cgo.
type sysctlScanner struct{}

func (sysctlScanner) tableID() string { return "sysctl" }

func (sysctlScanner) scan() ([]procEntry, error) {
	kprocs, err := unix.SysctlKinfoProcSlice("kern.proc.all")
	if err != nil {
		return nil, fmt.Errorf("sysctl kern.proc.all: %w", err)
	}
	out := make([]procEntry, 0, len(kprocs))
	for i := range kprocs {
		entry, ok := kinfoToEntry(&kprocs[i])
		if ok {
			out = append(out, entry)
		}
	}
	return out, nil
}

func (sysctlScanner) startToken(pid int) (string, error) {
	if pid <= 1 {
		return "", fmt.Errorf("%w: invalid pid %d", ErrIdentityMismatch, pid)
	}
	kp, err := unix.SysctlKinfoProc("kern.proc.pid", pid)
	if err != nil {
		// x/sys reports the empty answer for a pid nothing has as EIO.
		if errors.Is(err, unix.EIO) {
			err = errProcNotLive
		}
		return "", fmt.Errorf("%w: sysctl kern.proc.pid %d: %w", ErrIdentityMismatch, pid, err)
	}
	entry, ok := kinfoToEntry(kp)
	if !ok || entry.pid != pid {
		return "", fmt.Errorf("%w: pid %d: %w", ErrIdentityMismatch, pid, errProcNotLive)
	}
	return entry.startToken, nil
}

// kinfoStart is the start time of a process, the integers its token spells.
type kinfoStart struct {
	sec  int64
	usec int32
}

func (s kinfoStart) token() string {
	return strconv.FormatInt(s.sec, 10) + "." + strconv.FormatInt(int64(s.usec), 10)
}

// liveKinfo returns the pid and start time of a process that can be signaled.
// P_stat is the state of the process, not of its main thread: XNU makes a
// process a zombie only when its last thread exits, so a process whose main
// thread alone has exited still reads as live here.
func liveKinfo(kp *unix.KinfoProc) (int, kinfoStart, bool) {
	pid := int(kp.Proc.P_pid)
	if pid <= 1 || !kinfoCanBeSignaled(kp) {
		return 0, kinfoStart{}, false
	}
	start := kinfoStart{sec: kp.Proc.P_starttime.Sec, usec: kp.Proc.P_starttime.Usec}
	if start.sec <= 0 && start.usec <= 0 {
		return 0, kinfoStart{}, false
	}
	return pid, start, true
}

func kinfoEntry(kp *unix.KinfoProc, pid int, token string) procEntry {
	return procEntry{pid: pid, ppid: int(kp.Eproc.Ppid), pgid: int(kp.Eproc.Pgid), startToken: token}
}

func kinfoToEntry(kp *unix.KinfoProc) (procEntry, bool) {
	pid, start, ok := liveKinfo(kp)
	if !ok {
		return procEntry{}, false
	}
	return kinfoEntry(kp, pid, start.token()), true
}

func (sysctlScanner) newSweeper() sweeper {
	return &sysctlSweeper{byPID: map[int]procEntry{}, known: map[int]kinfoStart{}, spare: map[int]kinfoStart{}}
}

// sysctlSweeper is the periodic read on macOS. It keeps its maps between reads
// and spells a start token only for a process it has not seen, because it runs
// ten times a second. The buffer of the sysctl call itself belongs to x/sys and
// is allocated by every call. A result is valid until the next sweep.
type sysctlSweeper struct {
	byPID map[int]procEntry
	// known holds the start time of each entry of byPID, and spare is the map
	// the next read fills.
	known, spare map[int]kinfoStart
}

func (w *sysctlSweeper) sweep(bool) (sweepResult, error) {
	kprocs, err := unix.SysctlKinfoProcSlice("kern.proc.all")
	if err != nil {
		return sweepResult{}, fmt.Errorf("sysctl kern.proc.all: %w", err)
	}
	next := w.spare
	clear(next)
	for i := range kprocs {
		pid, start, ok := liveKinfo(&kprocs[i])
		if !ok {
			continue
		}
		var token string
		if was, seen := w.known[pid]; seen && was == start {
			token = w.byPID[pid].startToken
		} else {
			token = start.token()
		}
		next[pid] = start
		w.byPID[pid] = kinfoEntry(&kprocs[i], pid, token)
	}
	for pid := range w.byPID {
		if _, live := next[pid]; !live {
			delete(w.byPID, pid)
		}
	}
	w.known, w.spare = next, w.known
	return sweepResult{byPID: w.byPID}, nil
}

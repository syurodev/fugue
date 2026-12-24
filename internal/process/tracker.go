//go:build unix

package process

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"slices"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

// trackerInterval is how often the descendant tracker snapshots the OS process
// table. 100 ms catches short-lived forks and setsid helpers in normal CLI
// tool loops; the sweep is shared by all trees so that its idle cost stays
// under 1% of a core and does not grow with them (see descendantMonitor).
//
// Limitation: a child that calls setsid() and whose parent exits inside a single
// 100 ms window between two snapshots can escape tracking. Because user-space
// polling cannot close that race without a kernel container (cgroups v2), stop
// outcomes on macOS and uncontained Linux are always StopProofUnknown.
const trackerInterval = 100 * time.Millisecond

// procTableSource reads the OS process table for descendant tracking and start-time checks.
// Two implementations exist: procfsScanner on Linux (/proc/<pid>/stat) and
// sysctlScanner on macOS (sysctl kern.proc.all).
type procTableSource interface {
	// tableID names the table read, so trackers of one table share a sweep.
	tableID() string
	scan() ([]procEntry, error)
	startToken(pid int) (string, error)
}

// descendantTracker records every process seen in the leader's process group
// or reachable from a tracked process via ppid, retaining processes even after
// they reparent to init or call setsid().
type descendantTracker struct {
	leaderPID int
	source    procTableSource

	mu         sync.Mutex
	tracked    map[int]string // pid -> startToken when first observed
	scanSeq    uint64
	lastMerged uint64
	monitor    *descendantMonitor
	// stopOnly is Options.StopOnly.
	stopOnly bool

	leaderExited atomic.Bool
}

func newDescendantTracker(leaderPID int, leaderToken string, source procTableSource) *descendantTracker {
	tracked := make(map[int]string)
	if leaderPID > 1 && leaderToken != "" {
		tracked[leaderPID] = leaderToken
	}
	return &descendantTracker{
		leaderPID: leaderPID,
		source:    source,
		tracked:   tracked,
	}
}

// start records the tree as it is and hands it to the shared monitor.
func (d *descendantTracker) start(ctx context.Context, monitor *descendantMonitor) {
	d.monitor = monitor
	d.snapshot()
	monitor.add(ctx, d)
}

// release stops the periodic sweeps for this tree if it is verified empty.
func (d *descendantTracker) release() {
	if d.monitor != nil {
		d.monitor.release(d)
	}
}

// beginScan orders one read of the table against the others.
func (d *descendantTracker) beginScan() uint64 {
	d.mu.Lock()
	defer d.mu.Unlock()
	d.scanSeq++
	return d.scanSeq
}

func (d *descendantTracker) mergeScanLocked(ticket uint64, entries []procEntry) {
	d.mergeIndexLocked(ticket, indexProcEntries(entries))
}

// mergeIndexLocked merges a whole table that is already indexed by pid.
func (d *descendantTracker) mergeIndexLocked(ticket uint64, byPID map[int]procEntry) {
	if ticket > d.lastMerged {
		d.lastMerged = ticket
		d.pruneLocked(func(pid int, token string) bool {
			e, ok := byPID[pid]
			return ok && e.startToken == token
		})
	}
	mergeDescendants(d.tracked, d.leaderPID, byPID)
}

// pruneLocked drops the non-leader records whose process exited or whose pid
// was reused, before ancestry is propagated so a reused pid cannot taint new
// children. present is what one read of the table says, and a read with a newer
// ticket can still have listed the table earlier than the one that added a
// record. So a record is dropped only if its process is gone when asked now.
func (d *descendantTracker) pruneLocked(present func(pid int, token string) bool) {
	for pid, token := range d.tracked {
		if pid != d.leaderPID && !present(pid, token) && !d.stillRuns(pid, token) {
			delete(d.tracked, pid)
		}
	}
}

func (d *descendantTracker) stillRuns(pid int, token string) bool {
	return stillRuns(d.source, pid, token)
}

// stillRuns reports whether the process recorded as pid and token may still be
// running. Only an answer that it is gone, or that the pid has another process,
// says no: a table that cannot be read says nothing.
func stillRuns(source procTableSource, pid int, token string) bool {
	running, err := recordedProcess(source, pid, token)
	return running || err != nil
}

// recordedProcess reports whether source lists the process recorded as pid and
// token. An error means the table cannot say.
func recordedProcess(source procTableSource, pid int, token string) (bool, error) {
	got, err := source.startToken(pid)
	switch {
	case err == nil:
		return got == token, nil
	case errors.Is(err, errProcNotLive), errors.Is(err, fs.ErrNotExist), errors.Is(err, syscall.ESRCH):
		return false, nil
	default:
		return false, fmt.Errorf("read the start token of pid %d: %w", pid, err)
	}
}

func (d *descendantTracker) snapshot() {
	ticket := d.beginScan()
	entries, err := d.source.scan()
	if err != nil {
		return
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	d.mergeScanLocked(ticket, entries)
}

// applySweep records what a periodic sweep found. A partial one holds only the
// processes read this time, so presence in the listing is what keeps a record.
func (d *descendantTracker) applySweep(ticket uint64, res sweepResult) {
	if res.unchanged {
		return
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	if res.listed == nil {
		d.mergeIndexLocked(ticket, res.byPID)
		return
	}
	if ticket > d.lastMerged {
		d.lastMerged = ticket
		d.pruneLocked(func(pid int, _ string) bool { return res.listed[pid] })
	}
	mergeDescendants(d.tracked, d.leaderPID, indexProcEntries(d.withLeader(res.entries)))
}

// withLeader adds the leader's current token to a partial read that names the
// leader as a parent or a group, so a reused leader pid is noticed.
func (d *descendantTracker) withLeader(entries []procEntry) []procEntry {
	for _, e := range entries {
		if e.ppid != d.leaderPID && e.pgid != d.leaderPID {
			continue
		}
		token, err := d.source.startToken(d.leaderPID)
		if err != nil {
			return entries
		}
		return append(slices.Clip(entries), procEntry{pid: d.leaderPID, startToken: token})
	}
	return entries
}

func mergeDescendants(tracked map[int]string, leaderPID int, byPID map[int]procEntry) {
	leaderReused := syncLeaderTracked(tracked, leaderPID, byPID)
	// Fixed-point propagation through ppid chains and pgid membership.
	for {
		added := false
		for _, e := range byPID {
			if !shouldTrackEntry(tracked, leaderPID, leaderReused, e) {
				continue
			}
			tracked[e.pid] = e.startToken
			added = true
		}
		if !added {
			return
		}
	}
}

func indexProcEntries(entries []procEntry) map[int]procEntry {
	byPID := make(map[int]procEntry, len(entries))
	for _, e := range entries {
		if e.pid > 1 && e.startToken != "" {
			byPID[e.pid] = e
		}
	}
	return byPID
}

func syncLeaderTracked(tracked map[int]string, leaderPID int, byPID map[int]procEntry) bool {
	leader, ok := byPID[leaderPID]
	if !ok {
		return false
	}
	want, seen := tracked[leaderPID]
	if !seen {
		tracked[leaderPID] = leader.startToken
		return false
	}
	return want != leader.startToken
}

func shouldTrackEntry(tracked map[int]string, leaderPID int, leaderReused bool, e procEntry) bool {
	if _, already := tracked[e.pid]; already {
		return false
	}
	if leaderReused && (e.pgid == leaderPID || e.ppid == leaderPID) {
		return false
	}
	if e.pgid == leaderPID && leaderPID > 1 {
		return true
	}
	_, parentTracked := tracked[e.ppid]
	return parentTracked
}

// liveTrackedPIDs takes a fresh snapshot and returns all tracked PIDs (excluding
// leaderPID, which Stop signals via os.Process/group) whose current startToken
// still matches the recorded token. A PID whose startToken differs is never
// returned (protecting against PID reuse).
func (d *descendantTracker) liveTrackedPIDs() (live []int, readable bool) {
	ticket := d.beginScan()
	entries, err := d.source.scan()
	if err != nil {
		return nil, false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	d.mergeScanLocked(ticket, entries)

	current := make(map[int]string, len(entries))
	for _, e := range entries {
		current[e.pid] = e.startToken
	}

	for pid, wantToken := range d.tracked {
		if pid == d.leaderPID || pid <= 1 || wantToken == "" {
			continue
		}
		if gotToken, ok := current[pid]; ok && gotToken == wantToken {
			live = append(live, pid)
		}
	}
	return live, true
}

// signalTracked sends sig to every verified live tracked descendant PID.
func (d *descendantTracker) signalTracked(sig syscall.Signal) error {
	// An unreadable table gives nothing to signal and does not end the
	// escalation: hasLiveDescendants reports survivors until it reads again.
	live, _ := d.liveTrackedPIDs()
	var errs []error
	for _, pid := range live {
		if err := d.killVerifiedPID(pid, sig); err != nil {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

func (d *descendantTracker) killVerifiedPID(pid int, sig syscall.Signal) error {
	err := syscall.Kill(pid, sig)
	if err == nil || errors.Is(err, syscall.ESRCH) {
		return nil
	}
	// On macOS (XNU), signaling a process that just transitioned to SZOMB (for
	// example, after signalTree signaled its process group) returns EPERM once
	// it is reparented to launchd. Ignore EPERM if the PID is no longer active.
	if errors.Is(err, syscall.EPERM) && !d.isActivePID(pid) {
		return nil
	}
	return fmt.Errorf("signal tracked pid %d: %w", pid, err)
}

func (d *descendantTracker) isActivePID(pid int) bool {
	_, err := d.source.startToken(pid)
	return err == nil
}

func (d *descendantTracker) hasLiveDescendants() bool {
	live, readable := d.liveTrackedPIDs()
	// An unreadable table counts as survivors, so escalation goes on.
	return !readable || len(live) > 0
}

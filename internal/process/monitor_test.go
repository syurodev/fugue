//go:build unix

package process

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"

	"github.com/google/go-cmp/cmp"
	"github.com/google/go-cmp/cmp/cmpopts"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

// noGroup is a leader pid above pid_max, so no process group answers for it.
const noGroup = 1 << 30

// countingTable is a process table of tracked leaders that counts its reads.
type countingTable struct {
	scans atomic.Int64
	mu    sync.Mutex
	alive map[int]bool
}

func (c *countingTable) tableID() string { return "counting" }

func (c *countingTable) scan() ([]procEntry, error) {
	c.scans.Add(1)
	c.mu.Lock()
	defer c.mu.Unlock()
	out := make([]procEntry, 0, len(c.alive))
	for pid := range c.alive {
		out = append(out, procEntry{pid: pid, ppid: 1, pgid: pid, startToken: strconv.Itoa(pid)})
	}
	return out, nil
}

func (c *countingTable) startToken(pid int) (string, error) {
	c.mu.Lock()
	defer c.mu.Unlock()
	if !c.alive[pid] {
		return "", errProcNotLive
	}
	return strconv.Itoa(pid), nil
}

func (c *countingTable) exit(pid int) {
	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.alive, pid)
}

func TestTrackedTreesShareOneSweep(t *testing.T) {
	t.Parallel()
	for _, sessions := range []int{1, 8} {
		clk := clock.NewFake(testEpoch())
		table := &countingTable{alive: map[int]bool{}}
		monitor := descendantMonitor{clock: clk}
		trees := make([]*descendantTracker, sessions)
		for i := range trees {
			pid := noGroup + i
			table.alive[pid] = true
			trees[i] = newDescendantTracker(pid, strconv.Itoa(pid), table)
			trees[i].start(t.Context(), &monitor)
		}
		before := table.scans.Load()
		sweepOnce(t, clk)
		if got := table.scans.Load() - before; got != 1 {
			t.Errorf("%d sessions: %d reads in one tick, want 1", sessions, got)
		}

		monitor.mu.Lock()
		task := monitor.task
		monitor.mu.Unlock()
		for i, tree := range trees {
			table.exit(noGroup + i)
			tree.leaderExited.Store(true)
		}
		clk.Advance(trackerInterval)
		<-task.Done()
		if n := clk.Pending(); n != 0 {
			t.Errorf("%d sessions: %d timers armed with nothing to track", sessions, n)
		}
	}
}

func TestMonitorStartsNoSweepAfterClose(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(testEpoch())
	table := &countingTable{alive: map[int]bool{noGroup: true}}
	probe := NewSystemdProbe()
	probe.monitor.clock = clk
	first := newDescendantTracker(noGroup, strconv.Itoa(noGroup), table)
	first.start(t.Context(), &probe.monitor)
	probe.Close()
	second := newDescendantTracker(noGroup, strconv.Itoa(noGroup), table)
	second.start(t.Context(), &probe.monitor)
	if probeSweeping(probe) || clk.Pending() != 0 {
		t.Fatalf("sweeping = %v with %d timers after Close", probeSweeping(probe), clk.Pending())
	}
	if owned, err := second.owns(noGroup); err != nil || !owned {
		t.Fatalf("owns after Close = %v, %v; want true", owned, err)
	}
}

func TestStopEndsTheSweep(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(testEpoch())
	probe, _ := manualProbe(t)
	proc, err := Spawn(t.Context(), &Options{
		Argv:           []string{fakeVendorExe(t), fakeVendorFlag, fakeVendorModeNormal},
		Clock:          clk,
		SystemdRunPath: nonexistentSystemdRun,
		Probe:          probe,
	})
	if err != nil {
		t.Fatalf("Spawn: %v", err)
	}
	waitReady(t, proc.Stdout())
	drainStdout(t.Context(), proc.Stdout())
	if !probeSweeping(probe) {
		t.Fatal("a tree without a scope is not swept")
	}
	proof := stopAndDrive(t.Context(), t, clk, proc, nil)
	if proof.Reason != ReasonScopeUnavailable {
		t.Fatalf("proof = %+v", proof)
	}
	if probeSweeping(probe) {
		t.Fatal("still sweeping after the tree was stopped")
	}
}

// writeStat writes the stat line of one process of a fake /proc.
func writeStat(t *testing.T, root string, pid, ppid int) {
	t.Helper()
	dir := filepath.Join(root, strconv.Itoa(pid))
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	line := strconv.Itoa(pid) + " (vendor) S " + strconv.Itoa(ppid) + " " + strconv.Itoa(pid) +
		" 0 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 " + strconv.Itoa(1000+pid) + " 0 0\n"
	if err := os.WriteFile(filepath.Join(dir, "stat"), []byte(line), 0o600); err != nil {
		t.Fatal(err)
	}
}

func fakeProcRoot(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "sys/kernel/random"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := writeRootFile(root, "sys/kernel/random/boot_id", []byte("boot\n")); err != nil {
		t.Fatal(err)
	}
	return root
}

func sweptPIDs(t *testing.T, w sweeper, reread bool) []int {
	t.Helper()
	res, err := w.sweep(reread)
	if err != nil {
		t.Fatal(err)
	}
	pids := make([]int, 0, len(res.entries))
	for _, e := range res.entries {
		pids = append(pids, e.pid)
	}
	slices.Sort(pids)
	return pids
}

func TestProcfsSweepReadsOnlyUnsettledProcesses(t *testing.T) {
	t.Parallel()
	root := fakeProcRoot(t)
	writeStat(t, root, 10, 1)
	writeStat(t, root, 11, 10)
	// The parent of 30 is not listed yet.
	writeStat(t, root, 30, 29)
	writeStat(t, root, 31, 30)
	w := newProcfsScanner(root).newSweeper()
	check := func(step string, reread bool, want ...int) {
		t.Helper()
		if diff := cmp.Diff(want, sweptPIDs(t, w, reread), cmpopts.EquateEmpty()); diff != "" {
			t.Errorf("%s (-want +got):\n%s", step, diff)
		}
	}
	check("first sweep", false, 10, 11, 30, 31)
	check("settled processes are not read again", false, 30, 31)
	writeStat(t, root, 29, 1)
	writeStat(t, root, 40, 11)
	check("new processes and those still unsettled", false, 29, 30, 31, 40)
	check("nothing new", false)
	check("reread", true, 10, 11, 29, 30, 31, 40)
}

// writeForks sets the fork count of a fake /proc.
func writeForks(t *testing.T, root string, n int) {
	t.Helper()
	if err := writeRootFile(root, "stat", []byte("cpu 1 2 3\nprocesses "+strconv.Itoa(n)+"\nprocs_running 1\n")); err != nil {
		t.Fatal(err)
	}
}

func TestProcfsSweepSkipsTheListingWithoutAFork(t *testing.T) {
	t.Parallel()
	root := fakeProcRoot(t)
	writeForks(t, root, 5)
	writeStat(t, root, 10, 1)
	w := newProcfsScanner(root).newSweeper()
	check := func(step string, reread, unchanged bool, want ...int) {
		t.Helper()
		res, err := w.sweep(reread)
		if err != nil {
			t.Fatal(err)
		}
		got := make([]int, 0, len(res.entries))
		for _, e := range res.entries {
			got = append(got, e.pid)
		}
		slices.Sort(got)
		if diff := cmp.Diff(want, got, cmpopts.EquateEmpty()); diff != "" || res.unchanged != unchanged {
			t.Errorf("%s: unchanged = %v (-want +got):\n%s", step, res.unchanged, diff)
		}
	}
	check("first sweep", false, false, 10)
	// Not listed although present: nothing was forked.
	writeStat(t, root, 11, 10)
	check("no fork", false, true)
	check("a new member forces a read", true, false, 10, 11)
	// An unsettled process is read again whether or not anything was forked.
	writeStat(t, root, 30, 29)
	writeForks(t, root, 6)
	check("fork", false, false, 30)
	check("unsettled", false, false, 30)
}

// A process table that cannot be read must never look like an empty tree.
func TestUnreadableStatKeepsTheTree(t *testing.T) {
	t.Parallel()
	root := fakeProcRoot(t)
	// Reading a directory fails with EISDIR, which is not the answer of a
	// process that exited.
	if err := os.MkdirAll(filepath.Join(root, "10", "stat"), 0o700); err != nil {
		t.Fatal(err)
	}
	tracker := newDescendantTracker(noGroup, "boot:1", newProcfsScanner(root))
	tracker.tracked[10] = "boot:1010"
	if empty, err := tracker.empty(); err == nil || empty {
		t.Fatalf("empty() = %v, %v; want an error", empty, err)
	}
	if !tracker.hasLiveDescendants() {
		t.Fatal("an unreadable table counts as no survivors")
	}
	// Nothing can be signaled by pid, and that must not end the escalation.
	if err := tracker.signalTracked(syscall.SIGKILL); err != nil {
		t.Fatalf("signalTracked = %v", err)
	}
	// A read that does not list the record does not drop it either, and it
	// keeps the tree from ending.
	tracker.applySweep(tracker.beginScan(), sweepResult{byPID: map[int]procEntry{}})
	tracker.leaderExited.Store(true)
	if tracker.ended() {
		t.Fatal("a tree with an unreadable record counts as ended")
	}
}

// pausedScan runs during between the listing of an on-demand scan and the merge
// of its result.
type pausedScan struct {
	*procfsScanner
	during func()
}

func (p *pausedScan) scan() ([]procEntry, error) {
	entries, err := p.procfsScanner.scan()
	if during := p.during; during != nil {
		p.during = nil
		during()
	}
	return entries, err
}

func removeProc(t *testing.T, root string, pid int) {
	t.Helper()
	if err := os.RemoveAll(filepath.Join(root, strconv.Itoa(pid))); err != nil {
		t.Fatal(err)
	}
}

// The on-demand scan takes the newer ticket but listed the table before the
// sweep did. It must not drop what the sweep found: a sweep reads a settled
// process only once.
func TestStaleScanDoesNotDropWhatTheSweepFound(t *testing.T) {
	t.Parallel()
	root := fakeProcRoot(t)
	writeStat(t, root, 10, 1)
	writeStat(t, root, 11, 10)
	source := &pausedScan{procfsScanner: newProcfsScanner(root)}
	tracker := newDescendantTracker(10, "boot:1010", source)
	w := source.newSweeper()
	sweep := func(ticket uint64) {
		res, err := w.sweep(false)
		if err != nil {
			t.Fatal(err)
		}
		tracker.applySweep(ticket, res)
	}
	sweep(tracker.beginScan())
	ticket := tracker.beginScan()
	source.during = func() {
		writeStat(t, root, 12, 11)
		sweep(ticket)
	}
	if _, err := tracker.owns(10); err != nil {
		t.Fatal(err)
	}
	removeProc(t, root, 11)
	writeStat(t, root, 12, 1)
	sweep(tracker.beginScan())
	if owned, err := tracker.owns(12); err != nil || !owned {
		t.Fatalf("owns(re-parented daemon) = %v, %v; want true", owned, err)
	}
}

// The interval reread recovers a record that was lost for any reason, for trees
// the peer check consults.
func TestSettledProcessesAreRereadOnAnInterval(t *testing.T) {
	t.Parallel()
	for _, stopOnly := range []bool{false, true} {
		root := fakeProcRoot(t)
		writeStat(t, root, 10, 1)
		writeStat(t, root, 11, 10)
		clk := clock.NewFake(testEpoch())
		monitor := descendantMonitor{clock: clk}
		t.Cleanup(monitor.close)
		tracker := newDescendantTracker(10, "boot:1010", newProcfsScanner(root))
		tracker.stopOnly = stopOnly
		tracker.start(t.Context(), &monitor)
		has := func(pid int) bool {
			tracker.mu.Lock()
			defer tracker.mu.Unlock()
			_, ok := tracker.tracked[pid]
			return ok
		}
		sweepOnce(t, clk)
		tracker.mu.Lock()
		delete(tracker.tracked, 11)
		tracker.mu.Unlock()
		for range rereadInterval/trackerInterval - 1 {
			sweepOnce(t, clk)
		}
		if has(11) {
			t.Fatalf("stopOnly=%v: a settled process was read again before the interval", stopOnly)
		}
		// New processes are swept at the full rate either way.
		writeStat(t, root, 12, 10)
		sweepOnce(t, clk)
		if !has(12) {
			t.Errorf("stopOnly=%v: a new child was not found by the next sweep", stopOnly)
		}
		if has(11) == stopOnly {
			t.Errorf("stopOnly=%v: record recovered = %v after the interval", stopOnly, has(11))
		}
	}
}

// stuckTable answers on-demand questions at once and never finishes its second
// read of the whole table until released.
type stuckTable struct {
	countingTable
	stuck, release chan struct{}
}

func (s *stuckTable) scan() ([]procEntry, error) {
	entries, err := s.countingTable.scan()
	if s.scans.Load() == 2 {
		close(s.stuck)
		<-s.release
	}
	return entries, err
}

// Stop releases its tree; a sweep that takes long must not hold it up.
func TestReleaseDoesNotWaitForASweep(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(testEpoch())
	table := &stuckTable{countingTable: countingTable{alive: map[int]bool{noGroup: true}}, stuck: make(chan struct{}), release: make(chan struct{})}
	monitor := descendantMonitor{clock: clk}
	tree := newDescendantTracker(noGroup, strconv.Itoa(noGroup), table)
	tree.start(t.Context(), &monitor)
	advancePending(t.Context(), t, clk, trackerInterval)
	testutil.Await(t, table.stuck)

	table.exit(noGroup)
	tree.leaderExited.Store(true)
	released := make(chan struct{})
	supervise.Go(t.Context(), "test.release", func(context.Context) error {
		defer close(released)
		tree.release()
		return nil
	})
	t.Cleanup(func() {
		close(table.release)
		<-released
		monitor.close()
	})
	testutil.Await(t, released)
}

func TestSweepFailureIsLoggedOncePerStreak(t *testing.T) {
	t.Parallel()
	var logs testutil.SyncBuffer
	loop := newMonitorLoop(clock.NewFake(testEpoch()), slog.New(slog.NewTextHandler(&logs, nil)))
	broken := newDescendantTracker(noGroup, "1", fakeProcTable{err: os.ErrPermission})
	healthy := newDescendantTracker(noGroup, "1", fakeProcTable{})
	sweep := func(tree *descendantTracker) {
		delete(loop.sweepers, "fake")
		loop.sweepTable(t.Context(), "fake", []*descendantTracker{tree}, false)
	}
	for _, tree := range []*descendantTracker{broken, broken, broken, healthy, broken, broken} {
		sweep(tree)
	}
	if n := strings.Count(logs.String(), "process table sweep failed"); n != 2 {
		t.Fatalf("%d warnings for two runs of failures:\n%s", n, logs.String())
	}
}

type leaderTable struct {
	fakeProcTable
	leader string
}

func (l leaderTable) startToken(int) (string, error) { return l.leader, nil }

func TestPartialSweepIgnoresChildrenOfAReusedLeader(t *testing.T) {
	t.Parallel()
	for start, want := range map[string]bool{"leader": true, "someone-else": false} {
		tracker := newDescendantTracker(noGroup, "leader", leaderTable{leader: start})
		ticket := tracker.beginScan()
		tracker.applySweep(ticket, sweepResult{
			entries: []procEntry{{pid: 500, ppid: noGroup, pgid: 500, startToken: "child"}},
			listed:  map[int]bool{500: true, noGroup: true},
		})
		if _, got := tracker.tracked[500]; got != want {
			t.Errorf("leader started %q: child tracked = %v, want %v", start, got, want)
		}
	}
}

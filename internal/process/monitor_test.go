//go:build unix

package process

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"

	"github.com/google/go-cmp/cmp"
	"github.com/google/go-cmp/cmp/cmpopts"

	"github.com/syurodev/fugue/internal/platform/clock"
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
		return "", ErrIdentityMismatch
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
		var monitor descendantMonitor
		trees := make([]*descendantTracker, sessions)
		for i := range trees {
			pid := noGroup + i
			table.alive[pid] = true
			trees[i] = newDescendantTracker(pid, strconv.Itoa(pid), table, clk)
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
	first := newDescendantTracker(noGroup, strconv.Itoa(noGroup), table, clk)
	first.start(t.Context(), &probe.monitor)
	probe.Close()
	second := newDescendantTracker(noGroup, strconv.Itoa(noGroup), table, clk)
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
	probe := NewSystemdProbe()
	t.Cleanup(probe.Close)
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
func TestUnreadableStatFailsTheScan(t *testing.T) {
	t.Parallel()
	root := fakeProcRoot(t)
	// Reading a directory fails with EISDIR, which is not the answer of a
	// process that exited.
	if err := os.MkdirAll(filepath.Join(root, "10", "stat"), 0o700); err != nil {
		t.Fatal(err)
	}
	tracker := newDescendantTracker(10, "boot:1010", newProcfsScanner(root), clock.NewFake(testEpoch()))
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
	if _, err := tracker.source.scan(); !errors.Is(err, syscall.EISDIR) {
		t.Fatalf("scan = %v, want the read error", err)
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
		tracker := newDescendantTracker(noGroup, "leader", leaderTable{leader: start}, clock.NewFake(testEpoch()))
		ticket, _ := tracker.beginScan(true)
		tracker.applySweep(ticket, sweepResult{
			entries: []procEntry{{pid: 500, ppid: noGroup, pgid: 500, startToken: "child"}},
			listed:  map[int]bool{500: true, noGroup: true},
		})
		if _, got := tracker.tracked[500]; got != want {
			t.Errorf("leader started %q: child tracked = %v, want %v", start, got, want)
		}
	}
}

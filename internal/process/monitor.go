//go:build unix

package process

import (
	"context"
	"errors"
	"sync"
	"syscall"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// sweepGapLimit is the longest pause between two sweeps after which what an
// earlier one settled is read again: a host that was suspended may have missed
// any number of forks.
const sweepGapLimit = time.Second

// sweepResult is what one periodic read of the process table learned. A nil
// listed means entries is the whole table; otherwise entries holds only the
// processes read this time and listed every process that exists. unchanged says
// the table holds nothing new and was not read. byPID indexes a whole table,
// once for all its trees.
type sweepResult struct {
	entries   []procEntry
	listed    map[int]bool
	byPID     map[int]procEntry
	unchanged bool
}

// sweeper reads one process table periodically. reread forgets what earlier
// sweeps settled.
type sweeper interface {
	sweep(reread bool) (sweepResult, error)
}

// incrementalTable is a process table with a cheaper periodic read than scan.
type incrementalTable interface {
	newSweeper() sweeper
}

// wholeSweeper reads the whole table, which on macOS is one sysctl call.
type wholeSweeper struct{ source procTableSource }

func (w wholeSweeper) sweep(bool) (sweepResult, error) {
	entries, err := w.source.scan()
	return sweepResult{byPID: indexProcEntries(entries)}, err
}

// descendantMonitor runs the one periodic sweep that all tracked trees share,
// so its cost does not grow with the number of sessions. The loop exists only
// while a tree is tracked. A tree is tracked from spawn until it is verified
// empty, which may be long after its session ended: the peer check still has to
// recognise a survivor. The zero value is ready for use.
type descendantMonitor struct {
	mu      sync.Mutex
	members map[*descendantTracker]struct{}
	// joined names the tables that gained a member since the last sweep. What
	// was settled before a tree was tracked says nothing about that tree.
	joined map[string]bool
	task   *supervise.Task
	closed bool
}

func (m *descendantMonitor) add(ctx context.Context, clk clock.Clock, d *descendantTracker) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.closed {
		return
	}
	if m.members == nil {
		m.members = make(map[*descendantTracker]struct{})
		m.joined = make(map[string]bool)
	}
	m.members[d] = struct{}{}
	m.joined[d.source.tableID()] = true
	if m.task != nil {
		return
	}
	// The command that spawned the process ends long before its tree does.
	m.task = supervise.Go(context.WithoutCancel(ctx), "process.descendant_monitor", func(ctx context.Context) error {
		m.run(ctx, clk)
		return nil
	})
}

// release drops d if its tree is verified empty, and ends the loop with its
// last member instead of leaving it to the next tick.
func (m *descendantMonitor) release(d *descendantTracker) {
	if !d.ended() {
		return
	}
	m.mu.Lock()
	delete(m.members, d)
	task := m.idleTaskLocked()
	m.mu.Unlock()
	stopAndWait(task)
}

// close ends the loop and refuses new members. On-demand scans still work.
func (m *descendantMonitor) close() {
	m.mu.Lock()
	m.closed = true
	clear(m.members)
	task := m.idleTaskLocked()
	m.mu.Unlock()
	stopAndWait(task)
}

// idleTaskLocked takes the loop's task if nothing is left to track.
func (m *descendantMonitor) idleTaskLocked() *supervise.Task {
	if len(m.members) > 0 {
		return nil
	}
	task := m.task
	m.task = nil
	return task
}

func stopAndWait(task *supervise.Task) {
	if task == nil {
		return
	}
	task.Stop()
	<-task.Done()
}

// monitorLoop is the state one run of the loop owns, so a loop that is still
// finishing shares nothing with its successor.
type monitorLoop struct {
	clock    clock.Clock
	sweepers map[string]sweeper
	last     time.Time
}

func (m *descendantMonitor) run(ctx context.Context, clk clock.Clock) {
	loop := &monitorLoop{clock: clk, sweepers: make(map[string]sweeper), last: clk.Now()}
	for {
		timer := clk.NewTimer(trackerInterval)
		select {
		case <-ctx.Done():
			timer.Stop()
			return
		case <-timer.C():
		}
		if !m.tick(ctx, loop) {
			return
		}
	}
}

// tick sweeps each tracked table once, hands the result to its members and
// drops those whose tree is gone. It reports whether the loop should go on.
func (m *descendantMonitor) tick(ctx context.Context, loop *monitorLoop) bool {
	members, joined := m.takeMembers()
	now := loop.clock.Now()
	stale := now.Sub(loop.last) > sweepGapLimit
	loop.last = now

	for table, trees := range members {
		loop.sweepTable(table, trees, stale || joined[table])
	}
	var ended []*descendantTracker
	for _, trees := range members {
		for _, d := range trees {
			if d.ended() {
				ended = append(ended, d)
			}
		}
	}

	m.mu.Lock()
	defer m.mu.Unlock()
	// A loop that was told to stop may already have a successor.
	if ctx.Err() != nil {
		return false
	}
	for _, d := range ended {
		delete(m.members, d)
	}
	return m.idleTaskLocked() == nil
}

func (m *descendantMonitor) takeMembers() (map[string][]*descendantTracker, map[string]bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	members := make(map[string][]*descendantTracker)
	for d := range m.members {
		members[d.source.tableID()] = append(members[d.source.tableID()], d)
	}
	joined := m.joined
	m.joined = make(map[string]bool)
	return members, joined
}

func (l *monitorLoop) sweepTable(table string, trees []*descendantTracker, reread bool) {
	w, ok := l.sweepers[table]
	if !ok {
		if source, incremental := trees[0].source.(incrementalTable); incremental {
			w = source.newSweeper()
		} else {
			w = wholeSweeper{source: trees[0].source}
		}
		l.sweepers[table] = w
	}
	// Tickets are taken before the read, so a result that is older than an
	// on-demand scan never prunes what that scan found.
	tickets := make(map[*descendantTracker]uint64, len(trees))
	for _, d := range trees {
		if ticket, ok := d.beginScan(true); ok {
			tickets[d] = ticket
		}
	}
	if len(tickets) == 0 {
		return
	}
	res, err := w.sweep(reread)
	if err != nil {
		return
	}
	for d, ticket := range tickets {
		d.applySweep(ticket, res)
	}
}

// ended reports whether the tree is verified empty: the leader was reaped, its
// group has no member and no tracked process is alive. Nothing can join such a
// tree again, so it needs no more sweeps. An unreadable process counts as
// alive.
func (d *descendantTracker) ended() bool {
	if !d.leaderExited.Load() || groupHasMembers(d.leaderPID) {
		return false
	}
	d.mu.Lock()
	defer d.mu.Unlock()
	for pid, want := range d.tracked {
		// The leader was reaped; whatever holds its pid now is not it.
		if pid == d.leaderPID {
			continue
		}
		got, err := d.source.startToken(pid)
		if err == nil && got == want {
			return false
		}
		if errors.Is(err, syscall.EMFILE) || errors.Is(err, syscall.ENFILE) || errors.Is(err, syscall.ENOMEM) {
			return false
		}
	}
	return true
}

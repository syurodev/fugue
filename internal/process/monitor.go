//go:build unix

package process

import (
	"context"
	"log/slog"
	"slices"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

// rereadInterval is how often what earlier sweeps settled is read again. An
// incremental sweep never reads a settled process twice, so this bounds how long
// any mistake about one can last.
const rereadInterval = 2 * time.Second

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

// periodicTable is a process table with a cheaper periodic read than scan.
type periodicTable interface {
	newSweeper() sweeper
}

// wholeSweeper reads the whole table, for a source without its own sweeper.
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
	// clock times the sweeps, and nil means the wall clock. It is never the
	// clock of a spawn: a stop times its steps on that one, and the sweep is
	// shared by spawns that need not agree on it.
	clock   clock.Clock
	mu      sync.Mutex
	members map[*descendantTracker]struct{}
	// joined names the tables that gained a member since the last sweep. What
	// was settled before a tree was tracked says nothing about that tree.
	joined map[string]bool
	task   *supervise.Task
	// retired are loops told to stop that may still be finishing a sweep.
	retired []*supervise.Task
	closed  bool
}

func (m *descendantMonitor) add(ctx context.Context, d *descendantTracker) {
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
	clk := m.clock
	if clk == nil {
		clk = clock.Real{}
	}
	// The command that spawned the process ends long before its tree does.
	m.task = supervise.Go(context.WithoutCancel(ctx), "process.descendant_monitor", func(ctx context.Context) error {
		m.run(ctx, clk)
		return nil
	})
}

// release drops d if its tree is verified empty, and tells the loop to stop
// with its last member instead of leaving it to the next tick. It does not wait
// for the loop: it runs inside Stop, which must not depend on how long a sweep
// takes.
func (m *descendantMonitor) release(d *descendantTracker) {
	if !d.ended() {
		return
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	delete(m.members, d)
	m.stopIfIdleLocked()
}

// close ends the loop, waits for every loop this monitor ran and refuses new
// members. On-demand scans still work.
func (m *descendantMonitor) close() {
	m.mu.Lock()
	m.closed = true
	clear(m.members)
	m.stopIfIdleLocked()
	retired := m.retired
	m.retired = nil
	m.mu.Unlock()
	for _, task := range retired {
		<-task.Done()
	}
}

// stopIfIdleLocked retires the loop if nothing is left to track, and reports
// whether nothing is.
func (m *descendantMonitor) stopIfIdleLocked() bool {
	if len(m.members) > 0 {
		return false
	}
	if m.task == nil {
		return true
	}
	m.retired = append(slices.DeleteFunc(m.retired, finished), m.task)
	m.task.Stop()
	m.task = nil
	return true
}

func finished(task *supervise.Task) bool {
	select {
	case <-task.Done():
		return true
	default:
		return false
	}
}

// monitorLoop is the state one run of the loop owns, so a loop that is still
// finishing shares nothing with its successor.
type monitorLoop struct {
	clock    clock.Clock
	logger   *slog.Logger
	sweepers map[string]sweeper
	// reread is when each table was last read whole.
	reread map[string]time.Time
	// failing names the tables whose failure has been logged.
	failing map[string]bool
}

func newMonitorLoop(clk clock.Clock, logger *slog.Logger) *monitorLoop {
	return &monitorLoop{
		clock:    clk,
		logger:   logger,
		sweepers: make(map[string]sweeper),
		reread:   make(map[string]time.Time),
		failing:  make(map[string]bool),
	}
}

func (m *descendantMonitor) run(ctx context.Context, clk clock.Clock) {
	loop := newMonitorLoop(clk, slog.Default())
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
	for table, trees := range members {
		loop.sweepTable(ctx, table, trees, joined[table])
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
	return !m.stopIfIdleLocked()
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

// sweepTable reads one table for its trees. A table that only trees the peer
// check ignores share is not reread on the interval: their Stop reads the whole
// table itself, and new processes are still swept at the same rate.
func (l *monitorLoop) sweepTable(ctx context.Context, table string, trees []*descendantTracker, joined bool) {
	w, ok := l.sweepers[table]
	if !ok {
		if source, periodic := trees[0].source.(periodicTable); periodic {
			w = source.newSweeper()
		} else {
			w = wholeSweeper{source: trees[0].source}
		}
		l.sweepers[table] = w
	}
	now := l.clock.Now()
	guarded := slices.ContainsFunc(trees, func(d *descendantTracker) bool { return !d.stopOnly })
	reread := joined || guarded && now.Sub(l.reread[table]) >= rereadInterval
	// Tickets are taken before the read, so a result that is older than an
	// on-demand scan never prunes what that scan found.
	tickets := make(map[*descendantTracker]uint64, len(trees))
	for _, d := range trees {
		tickets[d] = d.beginScan()
	}
	res, err := w.sweep(reread)
	if err != nil {
		// Once for a run of failures, not ten times a second.
		if !l.failing[table] {
			l.logger.WarnContext(ctx, "process table sweep failed", "table", table, "error", err)
		}
		l.failing[table] = true
		delete(l.reread, table)
		return
	}
	delete(l.failing, table)
	if reread {
		l.reread[table] = now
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
	for pid, token := range d.tracked {
		// The leader was reaped; whatever holds its pid now is not it.
		if pid != d.leaderPID && d.stillRuns(pid, token) {
			return false
		}
	}
	return true
}

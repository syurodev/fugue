package app

// FUG-164 tool-call feed lines: when a team task's session records a tool
// call, the team event log gets a TaskToolCalled event whose channel line feeds
// the team events view. The sealed payload carries only the normalized tool
// name — never arguments, paths or output.
//
// Many agents can record tool calls at a high rate, so the feed is built to
// cost the transcript writer almost nothing and the database very little:
//   - observe is a non-blocking send into a bounded queue; a full queue drops
//     the line (the call itself is already journaled, only the feed line is
//     lost) and counts it,
//   - one supervised worker drains the queue in batches and appends each team's
//     lines in one transaction with one sequence read,
//   - session→task lookups are cached, including "not a team session", so a
//     solo vendor session costs one lookup per few seconds, not one per call,
//   - a task stops recording lines at maxToolLinesPerTask, so a chatty task
//     cannot flood the log.

import (
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"sync"
	"sync/atomic"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxToolLinesPerTask bounds the tool_call lines one task adds to the log.
	maxToolLinesPerTask = 200
	// toolQueueSize bounds the calls waiting for the worker.
	toolQueueSize = 4096
	// toolBatchSize bounds the calls one worker pass appends.
	toolBatchSize = 64
	// toolLineAttempts bounds the appends of one team batch: a concurrent
	// append to the same team moves its sequence, so the batch retries.
	toolLineAttempts = 3
	// maxTrackedToolTasks and maxTrackedToolSessions bound the worker's
	// counters and session cache; both are only guards, so hitting a bound
	// resets the map rather than growing forever.
	maxTrackedToolTasks    = 1024
	maxTrackedToolSessions = 2048
	// toolRefTTL and toolMissTTL age the session cache: a found task is
	// re-read to notice it ended, a session outside any team is re-read in case
	// it is assigned a task later.
	toolRefTTL  = 10 * time.Second
	toolMissTTL = 5 * time.Second
)

// taskToolCallPayload is the sealed payload of TaskToolCalled.
type taskToolCallPayload struct {
	Tool string `json:"tool"`
}

type toolLineCall struct {
	session string
	tool    string
}

type toolRefEntry struct {
	ref     vendorstore.TaskRef
	found   bool
	expires time.Time
}

// toolFeed batches tool-call feed lines. The maps are owned by the single
// worker (run) and are not synchronized; tests drive process directly.
type toolFeed struct {
	svc     *teamTaskService
	in      chan toolLineCall
	pending sync.WaitGroup
	dropped atomic.Int64
	// spawn starts the worker under the host's supervisor; the worker starts
	// on the first observed call, so an idle host holds no extra task.
	spawn   func(fn func(context.Context) error)
	mu      sync.Mutex
	started atomic.Bool
	refs    map[string]toolRefEntry
	lines   map[string]int
}

func newToolFeed(svc *teamTaskService) *toolFeed {
	return &toolFeed{
		svc: svc, in: make(chan toolLineCall, toolQueueSize),
		refs: make(map[string]toolRefEntry), lines: make(map[string]int),
	}
}

// observe queues one recorded tool call of a session. It never blocks the
// caller: with a full queue the line is dropped and counted.
func (f *toolFeed) observe(session, tool string) {
	f.pending.Add(1)
	select {
	case f.in <- toolLineCall{session: session, tool: tool}:
	default:
		f.pending.Done()
		f.dropped.Add(1)
	}
	f.ensureWorker()
}

// SetSpawner wires the supervised starter of the worker.
func (f *toolFeed) SetSpawner(spawn func(fn func(context.Context) error)) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.spawn = spawn
}

// ensureWorker starts the worker once. Calls that arrive before the spawner is
// wired only queue; the next call after it is wired starts the worker.
func (f *toolFeed) ensureWorker() {
	if f.started.Load() {
		return
	}
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.started.Load() || f.spawn == nil {
		return
	}
	f.started.Store(true)
	f.spawn(f.run)
}

// run is the worker loop; it stops with ctx.
func (f *toolFeed) run(ctx context.Context) error {
	batch := make([]toolLineCall, 0, toolBatchSize)
	for {
		select {
		case <-ctx.Done():
			return nil
		case c := <-f.in:
			batch = append(batch, c)
		}
		batch = f.fill(batch)
		f.process(ctx, batch)
		for range batch {
			f.pending.Done()
		}
		clear(batch)
		batch = batch[:0]
	}
}

// fill tops the batch up with whatever is already queued, without waiting.
func (f *toolFeed) fill(batch []toolLineCall) []toolLineCall {
	for len(batch) < toolBatchSize {
		select {
		case c := <-f.in:
			batch = append(batch, c)
		default:
			return batch
		}
	}
	return batch
}

// process appends the lines of one batch. Sessions outside a team, tasks that
// already ended, locked vaults, names that are not plain identifiers and tasks
// past the cap record nothing.
func (f *toolFeed) process(ctx context.Context, batch []toolLineCall) {
	if n := f.dropped.Swap(0); n > 0 {
		slog.WarnContext(ctx, "tool call feed queue was full; lines dropped", "dropped", n)
	}
	s := f.svc
	if s.vault == nil || s.vault.Snapshot().State != vault.StateUnlocked {
		return
	}
	for teamID, evs := range f.group(ctx, batch) {
		f.appendTeam(ctx, teamID, evs)
	}
}

// group turns the batch into per-team event lists, in call order, within each
// task's remaining line budget.
func (f *toolFeed) group(ctx context.Context, batch []toolLineCall) map[string][]*vendorstore.AppendTeamEventInput {
	out := make(map[string][]*vendorstore.AppendTeamEventInput)
	planned := make(map[string]int)
	for _, c := range batch {
		name, _, ok := normalizeToolName(c.tool)
		if !ok {
			continue
		}
		ref, ok := f.taskRef(ctx, c.session)
		if !ok || f.lines[ref.TaskID]+planned[ref.TaskID] >= maxToolLinesPerTask {
			continue
		}
		ev, ok := f.newEvent(ref.TaskID, name)
		if !ok {
			continue
		}
		planned[ref.TaskID]++
		out[ref.TeamID] = append(out[ref.TeamID], ev)
	}
	return out
}

func (f *toolFeed) newEvent(taskID, tool string) (*vendorstore.AppendTeamEventInput, bool) {
	payload, err := json.Marshal(taskToolCallPayload{Tool: tool})
	if err != nil {
		return nil, false
	}
	id, err := f.svc.ids.NewID()
	if err != nil {
		return nil, false
	}
	return &vendorstore.AppendTeamEventInput{
		EventID: id, TaskID: taskID, EventType: vendorstore.EventTaskToolCalled, ProtectedPayload: payload,
	}, true
}

// taskRef resolves the live team task of a session through the session cache.
func (f *toolFeed) taskRef(ctx context.Context, session string) (vendorstore.TaskRef, bool) {
	now := f.svc.now()
	if e, ok := f.refs[session]; ok && now.Before(e.expires) {
		return e.ref, e.found && !isTerminalTaskState(e.ref.State)
	}
	ref, found, err := f.svc.store.TaskRefForSession(ctx, session)
	if err != nil {
		return vendorstore.TaskRef{}, false
	}
	ttl := toolRefTTL
	if !found {
		ttl = toolMissTTL
	}
	if len(f.refs) >= maxTrackedToolSessions {
		clear(f.refs)
	}
	f.refs[session] = toolRefEntry{ref: ref, found: found, expires: now.Add(ttl)}
	if found && isTerminalTaskState(ref.State) {
		delete(f.lines, ref.TaskID)
	}
	return ref, found && !isTerminalTaskState(ref.State)
}

// appendTeam appends one team's lines in a single transaction, re-reading the
// team sequence when a concurrent append won the race, and falls back to one
// line at a time when the batch is refused for another reason.
func (f *toolFeed) appendTeam(ctx context.Context, teamID string, evs []*vendorstore.AppendTeamEventInput) {
	for range toolLineAttempts {
		seq, ok := f.teamSeq(ctx, teamID)
		if !ok {
			return
		}
		_, err := f.svc.store.AppendTeamEvents(ctx, teamID, seq, evs)
		if err == nil {
			f.count(evs)
			return
		}
		if !errors.Is(err, vendorstore.ErrSequenceConflict) {
			f.appendEach(ctx, teamID, evs)
			return
		}
	}
	slog.DebugContext(ctx, "recording the tool call lines kept conflicting", "team_id", teamID, "lines", len(evs))
}

func (f *toolFeed) appendEach(ctx context.Context, teamID string, evs []*vendorstore.AppendTeamEventInput) {
	for _, ev := range evs {
		f.appendOne(ctx, teamID, ev)
	}
}

func (f *toolFeed) appendOne(ctx context.Context, teamID string, ev *vendorstore.AppendTeamEventInput) {
	var err error
	for range toolLineAttempts {
		seq, ok := f.teamSeq(ctx, teamID)
		if !ok {
			return
		}
		if _, err = f.svc.store.AppendTeamEvent(ctx, teamID, seq, ev); err == nil {
			f.count([]*vendorstore.AppendTeamEventInput{ev})
			return
		}
		if !errors.Is(err, vendorstore.ErrSequenceConflict) {
			break
		}
	}
	slog.DebugContext(ctx, "recording the tool call line failed", "team_id", teamID, "task_id", ev.TaskID, "error_code", string(errcode.CodeOf(err)))
}

// teamSeq reads the team's last sequence; a vanished or still proposed team
// records nothing.
func (f *toolFeed) teamSeq(ctx context.Context, teamID string) (int64, bool) {
	seq, state, found, err := f.svc.store.TeamTailSeq(ctx, teamID)
	if err != nil || !found || state == vendorstore.TeamStateProposed {
		return 0, false
	}
	return seq, true
}

// count spends the budget of every appended line.
func (f *toolFeed) count(evs []*vendorstore.AppendTeamEventInput) {
	for _, ev := range evs {
		if len(f.lines) >= maxTrackedToolTasks {
			clear(f.lines)
		}
		f.lines[ev.TaskID]++
	}
}

func isTerminalTaskState(state vendorstore.TaskState) bool {
	switch state {
	case vendorstore.TaskStateDone, vendorstore.TaskStateFailed, vendorstore.TaskStateStopped, vendorstore.TaskStateCancelled:
		return true
	case vendorstore.TaskStateQueued, vendorstore.TaskStateStarting, vendorstore.TaskStateRunning, vendorstore.TaskStateAsking,
		vendorstore.TaskStateChecking, vendorstore.TaskStateReview, vendorstore.TaskStateIntegrating, vendorstore.TaskStateUnknown:
		return false
	default:
		return false
	}
}

// toolCallObserver adapts the feed to the transcript writer. It reads the team
// service when a call arrives because the team services are wired after the
// transcripts.
func (hp *HostProcess) toolCallObserver() ToolCallObserver {
	return func(_ context.Context, session, tool string) {
		if hp.rt.teamTasks != nil {
			hp.rt.teamTasks.feed.observe(session, tool)
		}
	}
}

package app

import (
	"context"
	"fmt"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/vendorstore"
)

const toolLineTestName = "Bash"

func toolCallLines(t *testing.T, f *activeTeamFixture) []vendorstore.TeamChannelMessage {
	t.Helper()
	rows, err := f.hp.vendorStore.TeamChannelMessages(t.Context(), f.teamID, vendorstore.TeamChannelPageQuery{Limit: 500})
	if err != nil {
		t.Fatalf("TeamChannelMessages: %v", err)
	}
	var out []vendorstore.TeamChannelMessage
	for i := range rows {
		if rows[i].Kind == vendorstore.ChannelKindToolCall {
			out = append(out, rows[i])
		}
	}
	return out
}

// ownFeed gives a test a feed of its own over the fixture's team service, so
// it shares no queue or cache with the host's running worker.
func ownFeed(f *activeTeamFixture) *toolFeed { return newToolFeed(f.rt.teamTasks) }

func TestToolFeedProjectsToolCallLine(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	feed := ownFeed(f)

	feed.process(ctx, []toolLineCall{
		{session: f.memberBinding.SessionID, tool: toolLineTestName},
		{session: f.memberBinding.SessionID, tool: "/etc/passwd -rf"},
		{session: "not-a-team-session", tool: toolLineTestName},
	})
	lines := toolCallLines(t, f)
	if len(lines) != 1 || lines[0].SenderTaskID != f.memberTaskID {
		t.Fatalf("tool_call lines = %+v, want one from the member task", lines)
	}
	page, err := f.rt.tasksService.PageChannel(ctx, f.teamID, f.memberTaskID, 0, 0, 0)
	if err != nil {
		t.Fatalf("PageChannel: %v", err)
	}
	found := false
	for i := range page {
		if page[i].Kind == vendorstore.ChannelKindToolCall && page[i].Content == toolLineTestName {
			found = true
		}
	}
	if !found {
		t.Fatalf("thread page = %+v, want a tool_call line with the tool name", page)
	}

	f.hp.Vault().Lock()
	feed.process(ctx, []toolLineCall{{session: f.memberBinding.SessionID, tool: "Read"}})
	if got := len(toolCallLines(t, f)); got != 1 {
		t.Fatalf("tool_call lines after a locked-vault call = %d, want 1 (fail closed)", got)
	}
}

// TestToolFeedCapsLinesPerTaskAcrossBatches covers the flood guard: a chatty
// task stops at maxToolLinesPerTask however its calls are batched.
func TestToolFeedCapsLinesPerTaskAcrossBatches(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	feed := ownFeed(f)
	calls := make([]toolLineCall, maxToolLinesPerTask+50)
	for i := range calls {
		calls[i] = toolLineCall{session: f.memberBinding.SessionID, tool: toolLineTestName}
	}
	for chunk := range sliceChunks(calls, toolBatchSize) {
		feed.process(t.Context(), chunk)
	}
	if got := len(toolCallLines(t, f)); got != maxToolLinesPerTask {
		t.Fatalf("tool_call lines = %d, want the cap %d", got, maxToolLinesPerTask)
	}
	if feed.lines[f.memberTaskID] != maxToolLinesPerTask {
		t.Fatalf("budget counter = %d, want %d", feed.lines[f.memberTaskID], maxToolLinesPerTask)
	}
}

func sliceChunks(calls []toolLineCall, size int) func(yield func([]toolLineCall) bool) {
	return func(yield func([]toolLineCall) bool) {
		for start := 0; start < len(calls); start += size {
			if !yield(calls[start:min(start+size, len(calls))]) {
				return
			}
		}
	}
}

// TestToolFeedSessionCacheAvoidsLookupsAndNoticesEndedTasks covers the cache:
// a session outside any team is remembered, a stale entry is re-read, and a
// task seen ended records nothing and forgets its budget.
func TestToolFeedSessionCacheAvoidsLookupsAndNoticesEndedTasks(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	ctx := t.Context()
	feed := ownFeed(f)

	if _, ok := feed.taskRef(ctx, "solo-session"); ok {
		t.Fatal("a session outside any team resolved a task")
	}
	if e, cached := feed.refs["solo-session"]; !cached || e.found {
		t.Fatalf("solo session cache = (%+v, %v), want a remembered miss", e, cached)
	}

	now := f.rt.teamTasks.now()
	session := f.memberBinding.SessionID
	feed.refs[session] = toolRefEntry{expires: now.Add(-time.Second)}
	ref, ok := feed.taskRef(ctx, session)
	if !ok || ref.TaskID != f.memberTaskID {
		t.Fatalf("stale entry = (%+v, %v), want the member task re-read", ref, ok)
	}

	feed.lines[f.memberTaskID] = 7
	feed.refs[session] = toolRefEntry{
		ref:     vendorstore.TaskRef{TeamID: f.teamID, TaskID: f.memberTaskID, State: vendorstore.TaskStateDone},
		found:   true,
		expires: now.Add(time.Hour),
	}
	if _, ok = feed.taskRef(ctx, session); ok {
		t.Fatal("a cached ended task resolved")
	}
	feed.refs[session] = toolRefEntry{expires: now.Add(-time.Second)}
	feed.taskRef(ctx, session)
	feed.refs[session] = toolRefEntry{
		ref:     vendorstore.TaskRef{TeamID: f.teamID, TaskID: f.memberTaskID, State: vendorstore.TaskStateDone},
		found:   true,
		expires: now.Add(-time.Second),
	}
	feed.lines[f.memberTaskID] = 7
	if _, ok = feed.taskRef(ctx, session); !ok {
		t.Fatal("the stale ended entry was not re-read")
	}
}

// TestToolFeedBoundsItsMaps covers the guard bounds: neither the session cache
// nor the budget counters grow without limit.
func TestToolFeedBoundsItsMaps(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	feed := ownFeed(f)
	for i := range maxTrackedToolSessions + 5 {
		feed.taskRef(t.Context(), fmt.Sprintf("solo-%d", i))
	}
	if len(feed.refs) > maxTrackedToolSessions {
		t.Fatalf("cached sessions = %d, want at most %d", len(feed.refs), maxTrackedToolSessions)
	}
	for i := range maxTrackedToolTasks + 5 {
		feed.count([]*vendorstore.AppendTeamEventInput{{TaskID: fmt.Sprintf("task-%d", i)}})
	}
	if len(feed.lines) > maxTrackedToolTasks {
		t.Fatalf("tracked tasks = %d, want at most %d", len(feed.lines), maxTrackedToolTasks)
	}
}

// TestToolFeedFallsBackToOneLineAtATimeWhenABatchIsRefused covers a batch that
// holds one event the log rejects: the good lines still land.
func TestToolFeedFallsBackToOneLineAtATimeWhenABatchIsRefused(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	feed := ownFeed(f)
	mk := func(id, task string) *vendorstore.AppendTeamEventInput {
		return &vendorstore.AppendTeamEventInput{
			EventID: id, TaskID: task, EventType: vendorstore.EventTaskToolCalled, ProtectedPayload: []byte(`{"tool":"Bash"}`),
		}
	}
	feed.appendTeam(t.Context(), f.teamID, []*vendorstore.AppendTeamEventInput{
		mk("fb-1", f.memberTaskID), mk("fb-bad", "no-such-task"), mk("fb-2", f.memberTaskID),
	})
	if got := len(toolCallLines(t, f)); got != 2 {
		t.Fatalf("tool_call lines = %d, want the two valid lines", got)
	}
	if _, ok := feed.teamSeq(t.Context(), "no-such-team"); ok {
		t.Fatal("an unknown team has a sequence")
	}
}

// TestToolFeedQueueDropsWhenFullAndWorkerDrainsInBatches covers the spam path:
// observe never blocks, a full queue drops and counts, and the worker settles
// the rest through the session cache with one lookup for a solo session.
func TestToolFeedQueueDropsWhenFullAndWorkerDrainsInBatches(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	feed := ownFeed(f)
	for range toolQueueSize + 3 {
		feed.observe("solo-session", toolLineTestName)
	}
	if len(feed.in) != toolQueueSize || feed.dropped.Load() != 3 {
		t.Fatalf("queued %d, dropped %d, want %d and 3", len(feed.in), feed.dropped.Load(), toolQueueSize)
	}

	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan struct{})
	go func() {
		defer close(done)
		if err := feed.run(ctx); err != nil {
			t.Errorf("run: %v", err)
		}
	}()
	feed.pending.Wait()
	cancel()
	<-done
	if len(feed.refs) != 1 || len(feed.in) != 0 || feed.dropped.Load() != 0 {
		t.Fatalf("after draining: %d cached sessions, %d queued, %d dropped, want 1, 0, 0", len(feed.refs), len(feed.in), feed.dropped.Load())
	}
	if len(toolCallLines(t, f)) != 0 {
		t.Fatal("a solo session produced team lines")
	}
}

// TestToolCallObserverIgnoresCallsBeforeTheTeamServicesExist covers startup:
// the observer is wired before the team services, so it must not panic.
func TestToolCallObserverIgnoresCallsBeforeTheTeamServicesExist(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	hp := &HostProcess{rt: &HostRuntime{}}
	hp.toolCallObserver()(t.Context(), "s", toolLineTestName)
	f.hp.toolCallObserver()(t.Context(), "solo-session", toolLineTestName)
}

// TestToolFeedStartsItsWorkerOnTheFirstWiredCallOnce covers the lazy worker: a
// call before the spawner is wired only queues, the next one starts exactly
// one worker, and it settles everything queued.
func TestToolFeedStartsItsWorkerOnTheFirstWiredCallOnce(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	feed := ownFeed(f)
	feed.observe("solo-session", toolLineTestName)
	if feed.started.Load() {
		t.Fatal("a worker started before the spawner was wired")
	}

	ctx, cancel := context.WithCancel(t.Context())
	var workers sync.WaitGroup
	spawns := 0
	feed.SetSpawner(func(fn func(context.Context) error) {
		spawns++
		workers.Add(1)
		go func() {
			defer workers.Done()
			if err := fn(ctx); err != nil {
				t.Errorf("worker: %v", err)
			}
		}()
	})
	feed.observe("solo-session", toolLineTestName)
	feed.observe("solo-session", toolLineTestName)
	feed.pending.Wait()
	cancel()
	workers.Wait()
	if spawns != 1 || !feed.started.Load() {
		t.Fatalf("spawns = %d, want exactly one worker", spawns)
	}
}

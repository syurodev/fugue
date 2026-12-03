package app

// Per-session board metrics cache (FUG-164). GetTeam is called on every board
// refresh while many agents may be spamming tool calls, so a session's usage,
// tool counts and spans are recomputed only when its journal sequence moved:
// every append (a new item or an update of one) advances the sequence, so an
// unchanged sequence proves unchanged metrics, and a finished session is read
// once for good.

import (
	"context"
	"sync"

	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// maxSpansPerTask caps the spans one task lists; the cache keeps this many
	// of the newest calls per session.
	maxSpansPerTask = 128
	// minSpansPerTask is the floor the team budget never goes under.
	minSpansPerTask = 16
	// teamSpanBudget bounds the spans of one GetTeam response across all tasks.
	teamSpanBudget = 2000
	// maxCachedSessions bounds the cache; reaching it resets the cache, since
	// entries are cheap to rebuild and the bound only guards a long-lived host.
	maxCachedSessions = 2048
)

// ToolSpanView is one tool call of a task. The name is the normalized tool
// name only; DurationMs is 0 until the call finishes.
type ToolSpanView struct {
	Name       string
	Kind       string
	StartedAt  int64
	DurationMs int64
	Status     string
}

// sessionMetrics is the cached board metrics of one session at one journal
// sequence. Its slices are shared between readers and never mutated.
type sessionMetrics struct {
	seq   int64
	usage UsageView
	tools []ToolUsageView
	calls uint32
	spans []ToolSpanView
}

// boardState holds what the team read model needs beyond the store: the
// account service for quota estimates and the per-session metrics cache.
type boardState struct {
	accounts *AccountsService
	mu       sync.Mutex
	cache    map[string]sessionMetrics
}

func (b *boardState) cached(sessionID string, seq int64) (sessionMetrics, bool) {
	b.mu.Lock()
	defer b.mu.Unlock()
	m, ok := b.cache[sessionID]
	return m, ok && m.seq == seq
}

func (b *boardState) store(sessionID string, m *sessionMetrics) {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.cache == nil || len(b.cache) >= maxCachedSessions {
		b.cache = make(map[string]sessionMetrics)
	}
	b.cache[sessionID] = *m
}

// spansPerTask splits the team span budget across the tasks that have a
// session, within [minSpansPerTask, maxSpansPerTask].
func spansPerTask(tasks int) int {
	if tasks < 1 {
		return maxSpansPerTask
	}
	return min(maxSpansPerTask, max(minSpansPerTask, teamSpanBudget/tasks))
}

// sessionMetricsFor returns the metrics of every session in ids, reading the
// store only for the sessions whose journal sequence differs from the cache,
// with one query per kind of metric for all of them.
func (s *TasksService) sessionMetricsFor(ctx context.Context, ids []string) (map[string]sessionMetrics, error) {
	out := make(map[string]sessionMetrics, len(ids))
	if len(ids) == 0 {
		return out, nil
	}
	seqs, err := s.store.SessionsLastSequence(ctx, ids)
	if err != nil {
		return nil, boundaryError("read session sequences", err)
	}
	var misses []string
	for _, id := range ids {
		if m, ok := s.board.cached(id, seqs[id]); ok {
			out[id] = m
			continue
		}
		misses = append(misses, id)
	}
	if len(misses) == 0 {
		return out, nil
	}
	fresh, err := s.readSessionMetrics(ctx, misses)
	if err != nil {
		return nil, err
	}
	for id := range fresh {
		m := fresh[id]
		m.seq = seqs[id]
		s.board.store(id, &m)
		out[id] = m
	}
	return out, nil
}

// readSessionMetrics reads usage, tool counts and the newest spans of the
// sessions with three queries.
func (s *TasksService) readSessionMetrics(ctx context.Context, ids []string) (map[string]sessionMetrics, error) {
	totals, err := s.store.SessionsUsage(ctx, ids)
	if err != nil {
		return nil, boundaryError("read task usage", err)
	}
	counts, err := s.store.SessionsToolCalls(ctx, ids, maxTaskTools*4)
	if err != nil {
		return nil, boundaryError("read task tool calls", err)
	}
	spans, err := s.store.SessionsToolSpans(ctx, ids, maxSpansPerTask)
	if err != nil {
		return nil, boundaryError("read task tool spans", err)
	}
	out := make(map[string]sessionMetrics, len(ids))
	for _, id := range ids {
		t := totals[id]
		calls := counts[id]
		out[id] = sessionMetrics{
			usage: usageFromTotals(&t),
			tools: aggregateTools(calls.Counts),
			calls: clampUint32(int(min(calls.Total, int64(maxInt32)))),
			spans: spanViews(spans[id]),
		}
	}
	return out, nil
}

// maxInt32 is the largest call count the wire carries.
const maxInt32 = 1<<31 - 1

// spanViews normalizes the stored calls for the wire; a call whose name is not
// a plain identifier is dropped, never shown.
func spanViews(rows []vendorstore.ToolSpanRow) []ToolSpanView {
	out := make([]ToolSpanView, 0, len(rows))
	for i := range rows {
		name, kind, ok := normalizeToolName(rows[i].Name)
		if !ok {
			continue
		}
		out = append(out, ToolSpanView{
			Name: name, Kind: kind, StartedAt: rows[i].StartedAtMs,
			DurationMs: max(0, rows[i].DurationMs), Status: rows[i].Status,
		})
	}
	return out
}

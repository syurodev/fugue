package app

import (
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
)

// Rate limit of the agent database tools (database.mdx §9): 30 calls a minute
// for each session, counted across every fugue_db_* tool and every call that
// reaches a tool, refused or not, so a loop of reads cannot lift a table page
// by page at full speed.
const (
	agentDBCallLimit  = 30
	agentDBCallWindow = time.Minute
	// agentDBSweepAt is how many sessions the limiter tracks before it drops the
	// ones that have been quiet for a whole window.
	agentDBSweepAt = 1024
)

// agentCallLimiter is a sliding window per session on the host's clock.
type agentCallLimiter struct {
	clk   clock.Clock
	mu    sync.Mutex
	calls map[string][]time.Time
}

func newAgentCallLimiter(clk clock.Clock) *agentCallLimiter {
	return &agentCallLimiter{clk: clk, calls: make(map[string][]time.Time)}
}

// allow counts a call of the session and says whether it may run; when it may
// not, retry is how long until the oldest call leaves the window.
func (l *agentCallLimiter) allow(sessionID string) (retry time.Duration, ok bool) {
	now := l.clk.Now()
	l.mu.Lock()
	defer l.mu.Unlock()
	if len(l.calls) >= agentDBSweepAt {
		l.sweep(now)
	}
	window := l.fresh(l.calls[sessionID], now)
	if len(window) >= agentDBCallLimit {
		l.calls[sessionID] = window
		return window[0].Add(agentDBCallWindow).Sub(now), false
	}
	l.calls[sessionID] = append(window, now)
	return 0, true
}

// fresh keeps the calls that are still inside the window.
func (l *agentCallLimiter) fresh(calls []time.Time, now time.Time) []time.Time {
	cut := 0
	for cut < len(calls) && !calls[cut].After(now.Add(-agentDBCallWindow)) {
		cut++
	}
	return calls[cut:]
}

func (l *agentCallLimiter) sweep(now time.Time) {
	for id, calls := range l.calls {
		if len(l.fresh(calls, now)) == 0 {
			delete(l.calls, id)
		}
	}
}

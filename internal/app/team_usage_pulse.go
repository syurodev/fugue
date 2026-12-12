package app

// FUG-29 live team usage: when a vendor session records or updates a usage
// item, the team the session belongs to gets one "usage.updated" event on its
// `team:<id>` topic, so the board reads the team again without polling.
//
// The signal is throttled per team: the first report publishes at once, later
// reports inside the interval fold into one trailing publish when the interval
// ends. A busy turn (or many agents at once) therefore costs one publish and
// one board read per team per interval, and the last report is never lost. The
// event is live-only, like the vendor session activity: it carries the team's
// newest committed sequence, is never replayed, and holds no counter; the
// counters come from GetTeam, which a client that missed the signal reads on
// its next snapshot.

import (
	"context"
	"log/slog"
	"sync"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	// EventTeamUsageUpdated tells the subscribers of a team topic that a task
	// of the team reported usage.
	EventTeamUsageUpdated = "usage.updated"
	// usagePulseInterval is the shortest gap between two usage publishes of
	// one team.
	usagePulseInterval = 2 * time.Second
	// usageMissTTL ages the "session is not a team task" answer, in case the
	// session is assigned a task later.
	usageMissTTL = 5 * time.Second
	// maxUsageTracked bounds the session cache and the per-team publish times;
	// reaching it resets the map.
	maxUsageTracked = 2048
)

type usageTeamEntry struct {
	team    string
	expires time.Time
	found   bool
}

// teamUsagePulse turns usage reports of team sessions into throttled team
// topic signals. observe never blocks: it marks the session and wakes the one
// supervised worker (run), which owns the throttle state.
type teamUsagePulse struct {
	store    *vendorstore.Store
	hub      *EventHub
	clock    clock.Clock
	interval time.Duration

	mu       sync.Mutex
	sessions map[string]struct{}
	wake     chan struct{}

	// Worker-owned state; run and the tests that drive process directly are
	// its only users.
	teams map[string]usageTeamEntry
	last  map[string]time.Time
	dirty map[string]struct{}
}

func newTeamUsagePulse(store *vendorstore.Store, hub *EventHub, clk clock.Clock) *teamUsagePulse {
	return &teamUsagePulse{
		store: store, hub: hub, clock: clk, interval: usagePulseInterval,
		sessions: make(map[string]struct{}), wake: make(chan struct{}, 1),
		teams: make(map[string]usageTeamEntry), last: make(map[string]time.Time), dirty: make(map[string]struct{}),
	}
}

// observe records that a session reported usage. Sessions coalesce in a set,
// so a burst of reports of one session is one lookup, and no report is
// dropped.
func (p *teamUsagePulse) observe(session string) {
	p.mu.Lock()
	p.sessions[session] = struct{}{}
	p.mu.Unlock()
	select {
	case p.wake <- struct{}{}:
	default:
	}
}

// run is the worker loop; it stops with ctx.
func (p *teamUsagePulse) run(ctx context.Context) error {
	timer := p.clock.NewTimer(p.interval)
	timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-p.wake:
			p.process(ctx)
		case <-timer.C():
			p.flushDue(ctx)
		}
		timer.Stop()
		if wait, ok := p.nextWait(); ok {
			timer.Reset(wait)
		}
	}
}

// process marks the team of every session reported since the last pass.
func (p *teamUsagePulse) process(ctx context.Context) {
	p.mu.Lock()
	sessions := p.sessions
	p.sessions = make(map[string]struct{}, len(sessions))
	p.mu.Unlock()
	for session := range sessions {
		if team, ok := p.teamOf(ctx, session); ok {
			p.touch(ctx, team)
		}
	}
	p.prune()
}

// prune forgets the publish time of a team once its interval has passed and no
// trailing publish waits: a missing entry throttles exactly like an old one, so
// a long-lived host keeps only the teams that reported recently.
func (p *teamUsagePulse) prune() {
	now := p.clock.Now()
	for team, last := range p.last {
		if _, waiting := p.dirty[team]; !waiting && now.Sub(last) >= p.interval {
			delete(p.last, team)
		}
	}
}

// teamOf resolves the team of a session, caching both answers.
func (p *teamUsagePulse) teamOf(ctx context.Context, session string) (string, bool) {
	now := p.clock.Now()
	if e, ok := p.teams[session]; ok && (e.found || now.Before(e.expires)) {
		return e.team, e.found
	}
	ref, found, err := p.store.TaskRefForSession(ctx, session)
	if err != nil {
		return "", false
	}
	if len(p.teams) >= maxUsageTracked {
		clear(p.teams)
	}
	p.teams[session] = usageTeamEntry{team: ref.TeamID, found: found, expires: now.Add(usageMissTTL)}
	return ref.TeamID, found
}

// touch publishes for the team now when its interval has passed, else leaves a
// trailing publish for flushDue.
func (p *teamUsagePulse) touch(ctx context.Context, team string) {
	now := p.clock.Now()
	if last, ok := p.last[team]; ok && now.Sub(last) < p.interval {
		p.dirty[team] = struct{}{}
		return
	}
	p.publish(ctx, team, now)
}

// flushDue publishes the trailing signal of every team whose interval ended.
func (p *teamUsagePulse) flushDue(ctx context.Context) {
	now := p.clock.Now()
	for team := range p.dirty {
		if now.Sub(p.last[team]) >= p.interval {
			p.publish(ctx, team, now)
		}
	}
	p.prune()
}

// nextWait is how long until the earliest trailing publish is due.
func (p *teamUsagePulse) nextWait() (time.Duration, bool) {
	now := p.clock.Now()
	var wait time.Duration
	found := false
	for team := range p.dirty {
		due := max(0, p.interval-now.Sub(p.last[team]))
		if !found || due < wait {
			wait, found = due, true
		}
	}
	return wait, found
}

func (p *teamUsagePulse) publish(ctx context.Context, team string, now time.Time) {
	delete(p.dirty, team)
	if len(p.last) >= maxUsageTracked {
		clear(p.last)
	}
	p.last[team] = now
	seq, _, found, err := p.store.TeamTailSeq(ctx, team)
	if err != nil {
		slog.WarnContext(ctx, "reading the team tail for the usage signal failed", "team_id", team, "error_code", string(errcode.CodeOf(err)))
		return
	}
	if !found {
		return
	}
	eventSeq, seqErr := channelEventSeq(seq)
	if seqErr != nil {
		return
	}
	p.hub.PublishLive(TeamChannelTopicName(team), Event{Seq: eventSeq, Type: EventTeamUsageUpdated, Payload: []byte("{}")})
}

// usageObserver adapts the pulse to the transcript writer. It reads the pulse
// when a report arrives because the team services are wired after the
// transcripts.
func (hp *HostProcess) usageObserver() UsageObserver {
	return func(session string) {
		if hp.rt.teamUsage != nil {
			hp.rt.teamUsage.observe(session)
		}
	}
}

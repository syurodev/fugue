package app

import (
	"context"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const usagePulseTurn = "pulse-turn"

// subscribeTeam registers the team's topic and subscribes the app to it.
func subscribeTeam(t *testing.T, f *activeTeamFixture) *Subscription {
	t.Helper()
	f.rt.teamChannels.RegisterTeam(f.teamID)
	sub, err := f.rt.hub.Subscribe(t.Context(), SubscribeParams{Principal: testAppPrincipal, Topic: TeamChannelTopicName(f.teamID)})
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}
	t.Cleanup(sub.Close)
	return sub
}

// nextUsageEvent waits for the next team topic event and requires it to be the
// usage signal.
func nextUsageEvent(t *testing.T, sub *Subscription) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	ev, ok := sub.Next(ctx)
	if !ok || ev.Type != EventTeamUsageUpdated || !ev.Live {
		t.Fatalf("next event = %+v (ok %v), want a live %s event", ev, ok, EventTeamUsageUpdated)
	}
}

// assertNoMoreEvents checks that nothing else is queued; it ends the
// subscription.
func assertNoMoreEvents(t *testing.T, sub *Subscription) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	if ev, ok := sub.Next(ctx); ok {
		t.Fatalf("unexpected extra event %+v", ev)
	}
}

// TestUsagePulseThrottlesPerTeamAndKeepsTheLastReport drives the throttle
// state by hand: a burst inside the interval is one publish now and one
// trailing publish when the interval ends, never one per report.
func TestUsagePulseThrottlesPerTeamAndKeepsTheLastReport(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	sub := subscribeTeam(t, f)
	p := newTeamUsagePulse(f.hp.vendorStore, f.rt.hub, f.clk)
	ctx := t.Context()

	// Five reports of one session and one of a solo session are one publish.
	for range 5 {
		p.observe(f.memberBinding.SessionID)
	}
	p.observe("solo-session")
	p.process(ctx)
	nextUsageEvent(t, sub)
	if len(p.dirty) != 0 {
		t.Fatalf("dirty after the first report = %v, want none", p.dirty)
	}
	// Two sessions of the team report inside the interval: one trailing publish.
	p.observe(f.memberBinding.SessionID)
	p.observe(f.managerBinding.SessionID)
	p.process(ctx)
	if len(p.dirty) != 1 {
		t.Fatalf("dirty = %v, want the one team", p.dirty)
	}
	if wait, ok := p.nextWait(); !ok || wait != usagePulseInterval {
		t.Fatalf("nextWait = %v (%v), want the whole interval", wait, ok)
	}
	p.flushDue(ctx)
	f.clk.Advance(usagePulseInterval - time.Millisecond)
	p.flushDue(ctx)
	f.clk.Advance(time.Millisecond)
	p.flushDue(ctx)
	nextUsageEvent(t, sub)
	p.flushDue(ctx)
	if _, ok := p.nextWait(); ok {
		t.Fatal("a trailing publish is still due after it was published")
	}
	assertNoMoreEvents(t, sub)

	// The publish time is kept while it throttles and dropped once the interval
	// has passed with nothing waiting, so the map holds only recent teams.
	if len(p.last) != 1 {
		t.Fatalf("last = %v, want the team just published", p.last)
	}
	p.prune()
	if len(p.last) != 1 {
		t.Fatalf("last after an immediate prune = %v, want it kept inside the interval", p.last)
	}
	f.clk.Advance(usagePulseInterval)
	p.process(ctx)
	if len(p.last) != 0 {
		t.Fatalf("last after the interval = %v, want it pruned", p.last)
	}
}

// TestUsagePulseKeepsTheTimeOfATeamWithAWaitingPublish checks prune never drops
// a team whose trailing publish is still due.
func TestUsagePulseKeepsTheTimeOfATeamWithAWaitingPublish(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	p := newTeamUsagePulse(f.hp.vendorStore, f.rt.hub, f.clk)
	p.last[f.teamID] = f.clk.Now().Add(-2 * usagePulseInterval)
	p.dirty[f.teamID] = struct{}{}
	p.prune()
	if _, ok := p.last[f.teamID]; !ok {
		t.Fatal("prune dropped the time of a team with a waiting publish")
	}
}

// TestUsagePulseWorkerPublishesLeadingThenTrailing runs the real worker on the
// fake clock: the first report publishes at once, the second waits for the
// timer.
func TestUsagePulseWorkerPublishesLeadingThenTrailing(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	sub := subscribeTeam(t, f)
	p := newTeamUsagePulse(f.hp.vendorStore, f.rt.hub, f.clk)
	worker := supervise.Go(t.Context(), "test.usage_pulse", p.run)
	t.Cleanup(func() {
		worker.Stop()
		if err := worker.Wait(); err != nil {
			t.Errorf("worker: %v", err)
		}
	})

	p.observe(f.memberBinding.SessionID)
	nextUsageEvent(t, sub)
	armed := f.clk.Pending()
	p.observe(f.memberBinding.SessionID)
	if err := f.clk.BlockUntilPending(t.Context(), armed+1); err != nil {
		t.Fatalf("the trailing timer was never armed: %v", err)
	}
	f.clk.Advance(usagePulseInterval)
	nextUsageEvent(t, sub)
	assertNoMoreEvents(t, sub)
}

// recordMemberUsage records a usage item in the member task's session through
// the transcript writer, as the vendor adapter does.
func recordMemberUsage(t *testing.T, f *activeTeamFixture, id string, input, output int64, cost float64) {
	t.Helper()
	ctx := t.Context()
	store := f.hp.vendorStore
	sess, err := store.Snapshot(ctx, f.memberBinding.SessionID)
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	seq := sess.LastSequence
	if sess.State != vendorstore.StateRunning {
		if seq, err = store.Append(ctx, sess.ID, seq, &vendorstore.Event{
			Type: vendorstore.VendorTurnStarted, TurnID: usagePulseTurn, State: vendorstore.StateRunning,
		}); err != nil {
			t.Fatalf("append turn: %v", err)
		}
	}
	now := f.clk.Now()
	if err := f.hp.rt.transcripts.RecordItem(ctx, sess.ID, seq, &transcript.Item{
		ID: id, SessionID: sess.ID, TurnID: usagePulseTurn, Kind: transcript.Usage, CreatedAt: now, UpdatedAt: now,
		Metadata: transcript.UsageMetadata{InputTokens: input, OutputTokens: output, Cost: cost},
		Content:  transcript.UsageContent{},
	}, []byte("{}")); err != nil {
		t.Fatalf("RecordItem(usage): %v", err)
	}
}

// TestRuntimeUsageReachesGetTeamAndTheTeamTopic is the FUG-29 host evidence:
// usage the runtime reports through the transcript writer appears in GetTeam
// on the task and in the team total, and the team topic tells the board to
// read it again, once per throttle interval.
func TestRuntimeUsageReachesGetTeamAndTheTeamTopic(t *testing.T) {
	t.Parallel()
	f := newActiveTeamFixture(t, nil)
	sub := subscribeTeam(t, f)
	ctx := t.Context()

	recordMemberUsage(t, f, "pulse-u1", 100, 20, 0.25)
	nextUsageEvent(t, sub)
	view, err := f.rt.tasksService.GetTeam(ctx, f.teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	want := UsageView{InputTokens: 100, OutputTokens: 20, CostMinor: 25, Currency: usageCurrency}
	if got := boardNode(t, &view, f.memberTaskID).Usage; got != want {
		t.Fatalf("task usage = %+v, want %+v", got, want)
	}
	if view.TotalUsage != want {
		t.Fatalf("total usage = %+v, want %+v", view.TotalUsage, want)
	}

	// A second report inside the interval publishes nothing until the host
	// worker's timer fires; a third folds into the same trailing publish.
	armed := f.clk.Pending()
	recordMemberUsage(t, f, "pulse-u2", 10, 5, 0)
	recordMemberUsage(t, f, "pulse-u3", 10, 5, 0)
	if pendingErr := f.clk.BlockUntilPending(ctx, armed+1); pendingErr != nil {
		t.Fatalf("the trailing timer was never armed: %v", pendingErr)
	}
	f.clk.Advance(usagePulseInterval)
	nextUsageEvent(t, sub)
	view, err = f.rt.tasksService.GetTeam(ctx, f.teamID, "")
	if err != nil {
		t.Fatalf("GetTeam: %v", err)
	}
	if got := boardNode(t, &view, f.memberTaskID).Usage; got.InputTokens != 120 || got.OutputTokens != 30 {
		t.Fatalf("task usage after the burst = %+v, want 120 in / 30 out", got)
	}
}

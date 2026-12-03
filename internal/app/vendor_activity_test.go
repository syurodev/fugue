package app

import (
	"context"
	"encoding/json"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	actQueued     = "queued"
	actRequesting = "requesting"
	eventLive     = "live"
)

type publishedActivity struct {
	sessionID string
	activity  vendor.Activity
}

type activityRecorder struct {
	mu  sync.Mutex
	got []publishedActivity
}

func (r *activityRecorder) publish(sessionID string, a vendor.Activity) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.got = append(r.got, publishedActivity{sessionID, a})
}

func (r *activityRecorder) all() []publishedActivity {
	r.mu.Lock()
	defer r.mu.Unlock()
	return append([]publishedActivity(nil), r.got...)
}

func newTestBoard(t *testing.T) (*activityBoard, *clock.Fake, *activityRecorder) {
	t.Helper()
	clk := clock.NewFake(time.Date(2026, 12, 3, 9, 0, 0, 0, time.UTC))
	board := newActivityBoard(clk, func(name string, fn func(context.Context) error) *supervise.Task {
		return supervise.Go(t.Context(), name, fn)
	})
	rec := &activityRecorder{}
	board.publish = rec.publish
	return board, clk, rec
}

func waitPublished(t *testing.T, rec *activityRecorder, n int) {
	t.Helper()
	testutil.Spin(t, "the activity updates to be published", func() bool { return len(rec.all()) >= n })
}

func TestActivityBoardPublishesAtMostFourTimesASecondAndTheLastAlwaysGoesOut(t *testing.T) {
	t.Parallel()
	board, clk, rec := newTestBoard(t)
	board.Set("s1", vendor.Activity{Name: actQueued})
	// A burst inside one gap: only the first goes out now.
	for tokens := int64(1); tokens <= 20; tokens++ {
		board.Set("s1", vendor.Activity{Name: actRequesting, ThinkingTokens: tokens})
	}
	if got := rec.all(); len(got) != 1 || got[0].activity.Name != actQueued {
		t.Fatalf("published during the burst = %+v, want only the first", got)
	}
	if got := board.Get("s1"); got.ThinkingTokens != 20 {
		t.Fatalf("current activity = %+v, want the latest value readable at once", got)
	}
	if err := clk.BlockUntilPending(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
	clk.Advance(activityInterval)
	waitPublished(t, rec, 2)
	want := []publishedActivity{
		{"s1", vendor.Activity{Name: actQueued}},
		{"s1", vendor.Activity{Name: actRequesting, ThinkingTokens: 20}},
	}
	if diff := cmp.Diff(want, rec.all(), cmp.AllowUnexported(publishedActivity{})); diff != "" {
		t.Fatalf("published (-want +got):\n%s", diff)
	}
	// After a full gap the next change goes out at once.
	clk.Advance(activityInterval)
	board.Set("s1", vendor.Activity{})
	if got := rec.all(); len(got) != 3 || got[2].activity != (vendor.Activity{}) {
		t.Fatalf("published = %+v, want the clear sent at once after a quiet gap", got)
	}
}

func TestActivityBoardThrottlesEachSessionOnItsOwn(t *testing.T) {
	t.Parallel()
	board, _, rec := newTestBoard(t)
	board.Set("a", vendor.Activity{Name: actQueued})
	board.Set("b", vendor.Activity{Name: actQueued})
	if got := rec.all(); len(got) != 2 {
		t.Fatalf("published = %+v, want one immediate update for each session", got)
	}
}

func TestActivityBoardSendsTheClearWhenTheTurnEndsInsideTheGap(t *testing.T) {
	t.Parallel()
	board, clk, rec := newTestBoard(t)
	board.Set("s1", vendor.Activity{Name: actRequesting, ThinkingTokens: 3})
	board.Set("s1", vendor.Activity{})
	if err := clk.BlockUntilPending(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
	clk.Advance(activityInterval)
	waitPublished(t, rec, 2)
	if last := rec.all()[1]; last.activity != (vendor.Activity{}) {
		t.Fatalf("last published = %+v, want the clear", last)
	}
	testutil.Spin(t, "the finished session's bookkeeping to go", func() bool {
		board.mu.Lock()
		defer board.mu.Unlock()
		return len(board.sessions) == 0
	})
}

func TestActivityBoardIgnoresRepeatsAndClearsOfAnIdleSession(t *testing.T) {
	t.Parallel()
	board, _, rec := newTestBoard(t)
	board.Set("s1", vendor.Activity{})
	board.Forget("s1")
	board.Set("s1", vendor.Activity{Name: actQueued})
	board.Set("s1", vendor.Activity{Name: actQueued})
	if got := rec.all(); len(got) != 1 {
		t.Fatalf("published = %+v, want one", got)
	}
}

func TestEventHubPublishLiveKeepsTheCommittedSequenceAndSkipsCatchUp(t *testing.T) {
	t.Parallel()
	fd := &fakeDurable{}
	hub := newDurableHub(t, fd, testIncarnation)
	first := fd.mustCommit(t, hub, "e1")
	sub, err := hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindCLI), Topic: "d"})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	hub.PublishLive("d", Event{Seq: first.Seq, Type: eventLive, Key: "k", Payload: []byte("x"), LatestForKey: true})
	hub.PublishLive("missing", Event{Type: eventLive})
	got := collectN(t, t.Context(), sub, 1)
	if got[0].Type != eventLive || got[0].Seq != first.Seq {
		t.Fatalf("live event = %+v, want type live at the committed sequence %d", got[0], first.Seq)
	}
	// The live event moved nothing: the next commit is still the next sequence
	// and a reconnect from the cursor sees only the committed events.
	next := fd.mustCommit(t, hub, "e2")
	if next.Seq != first.Seq+1 {
		t.Fatalf("next commit seq = %d, want %d", next.Seq, first.Seq+1)
	}
}

func activityActorFixture(t *testing.T) (*VendorSessions, *actorTestSession, *transcriptFixture, *vendorSessionsTopic) {
	t.Helper()
	f := newTranscriptFixtureWithVault(t, cheapvault.Unlocked(t), nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapter: actorTestAdapter{session: session}, Vault: f.vault,
		Clock: f.clock, IDs: ids.NewSequence("actor-item-"),
	})
	topic, err := newVendorSessionsTopic(t.Context(), f.store, f.hub)
	if err != nil {
		t.Fatal(err)
	}
	topic.activity = manager.Activity
	manager.activity.publish = topic.publishActivity
	mustStartActorSession(t, manager)
	mustSendActorInput(t, manager, "go")
	return manager, session, f, topic
}

func nextActivityEvent(t *testing.T, sub *Subscription) vendorSessionActivity {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	ev, ok := sub.Next(ctx)
	if !ok || ev.Type != EventVendorSessionActivity {
		t.Fatalf("event = %+v (ok %v), want an activity event", ev, ok)
	}
	var out vendorSessionActivity
	if err := json.Unmarshal(ev.Payload, &out); err != nil {
		t.Fatal(err)
	}
	return out
}

func TestVendorActivityLifecycleThroughTheActorIsLiveOnlyAndResetsOnTurnEnd(t *testing.T) {
	t.Parallel()
	manager, session, f, topic := activityActorFixture(t)
	sub, err := f.hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindCLI), Topic: TopicVendorSessions})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	before := storedEvents(t, f)

	session.observations <- claude.Observation{Activity: &vendor.Activity{Name: actQueued}}
	if got := nextActivityEvent(t, sub); got.SessionID != testActorSessionID || got.Activity != actQueued {
		t.Fatalf("first event = %+v", got)
	}
	session.observations <- claude.Observation{Activity: &vendor.Activity{Name: actRequesting, ThinkingTokens: 42}}
	awaitActor(t, func() bool { return manager.Activity(testActorSessionID).ThinkingTokens == 42 })
	if snapshot := snapshotActivity(t, topic); snapshot.Activity != actRequesting || snapshot.ActivityThinkingTokens != 42 {
		t.Fatalf("snapshot activity = %+v, want the current value", snapshot)
	}
	// The throttled update goes out after the gap.
	if blockErr := f.clock.BlockUntilPending(t.Context(), 1); blockErr != nil {
		t.Fatal(blockErr)
	}
	f.clock.Advance(activityInterval)
	if got := nextActivityEvent(t, sub); got.Activity != actRequesting || got.ThinkingTokens != 42 {
		t.Fatalf("second event = %+v", got)
	}
	assertNothingStored(t, f, len(before))

	session.observations <- claude.Observation{TurnEnd: &claude.TurnEnd{TurnID: testFugueTurnID, Outcome: claude.OutcomeCompleted}}
	awaitActor(t, func() bool { return manager.Activity(testActorSessionID) == (vendor.Activity{}) })
	if snapshot := snapshotActivity(t, topic); snapshot.Activity != "" || snapshot.ActivityThinkingTokens != 0 {
		t.Fatalf("snapshot after the turn = %+v, want nothing live", snapshot)
	}
	mustCloseActorSessions(t, manager)
}

func storedEvents(t *testing.T, f *transcriptFixture) []vendorstore.RecordedEvent {
	t.Helper()
	events, err := f.store.EventsSince(t.Context(), testActorSessionID, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	return events
}

// assertNothingStored proves the activity never reached the store: the same
// number of events as before, and none carries the activity text.
func assertNothingStored(t *testing.T, f *transcriptFixture, before int) {
	t.Helper()
	after := storedEvents(t, f)
	if len(after) != before {
		t.Fatalf("store events %d -> %d: the activity wrote to the store", before, len(after))
	}
	for i := range after {
		raw, err := json.Marshal(after[i])
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(raw), actRequesting) || strings.Contains(string(raw), actQueued) {
			t.Fatalf("stored event %d carries activity text: %s", i, raw)
		}
	}
}

func TestVendorActivityResetsWhenTheProcessExits(t *testing.T) {
	t.Parallel()
	manager, session, _, _ := activityActorFixture(t)
	session.observations <- claude.Observation{Activity: &vendor.Activity{Name: actRequesting, ThinkingTokens: 9}}
	awaitActor(t, func() bool { return manager.Activity(testActorSessionID).ThinkingTokens == 9 })
	close(session.observations)
	awaitActor(t, func() bool { return manager.Activity(testActorSessionID) == (vendor.Activity{}) })
}

func snapshotActivity(t *testing.T, topic *vendorSessionsTopic) VendorSessionView {
	t.Helper()
	payload, _, err := topic.Snapshot(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	var snap vendorSessionsSnapshot
	if err := json.Unmarshal(payload, &snap); err != nil {
		t.Fatal(err)
	}
	for i := range snap.Sessions {
		if snap.Sessions[i].ID == testActorSessionID {
			return snap.Sessions[i]
		}
	}
	t.Fatalf("the snapshot lacks session %s", testActorSessionID)
	return VendorSessionView{}
}

func TestPublishActivityPayloadHoldsOnlyTheIDAndTheShortValues(t *testing.T) {
	t.Parallel()
	fd := &fakeDurable{}
	hub := newDurableHub(t, fd, testIncarnation)
	committed := fd.mustCommit(t, hub, "e1")
	topic := &vendorSessionsTopic{hub: hub, published: committed.Seq}
	// publishActivity writes to the vendor-sessions topic; register a stand-in with that name.
	if regErr := hub.RegisterDurable(TopicVendorSessions, fd); regErr != nil {
		t.Fatal(regErr)
	}
	live, err := hub.Subscribe(t.Context(), SubscribeParams{Principal: string(KindCLI), Topic: TopicVendorSessions})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(live.Close)

	topic.publishActivity("s1", vendor.Activity{Name: actRequesting, ThinkingTokens: 5})
	topic.publishActivity("s1", vendor.Activity{})
	got := collectN(t, t.Context(), live, 2)
	want := []string{
		`{"session_id":"s1","activity":"requesting","activity_thinking_tokens":5}`,
		`{"session_id":"s1"}`,
	}
	for i := range got {
		if string(got[i].Payload) != want[i] {
			t.Fatalf("payload %d = %s, want %s", i, got[i].Payload, want[i])
		}
		if got[i].Type != EventVendorSessionActivity || got[i].Seq != committed.Seq || !got[i].Live || got[i].Key != "s1" {
			t.Fatalf("event %d = %+v", i, got[i])
		}
	}
	if !got[0].LatestForKey || got[1].LatestForKey {
		t.Fatal("an update may coalesce; the clear is the final state of its key and must not")
	}
}

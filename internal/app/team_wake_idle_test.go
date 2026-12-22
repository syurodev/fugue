package app

// FUG-585: held mail must cost the idle host nothing but a slow retry. The
// tests run the real wake loop on a fake clock and record the timers it arms,
// one for each pass that leaves mail waiting.

import (
	"context"
	"path/filepath"
	"slices"
	"sync"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// armCountingClock is a fake clock that records the timers armed on it.
type armCountingClock struct {
	*clock.Fake
	mu    sync.Mutex
	armed []time.Duration
}

func (c *armCountingClock) NewTimer(d time.Duration) clock.Timer {
	c.mu.Lock()
	c.armed = append(c.armed, d)
	c.mu.Unlock()
	return c.Fake.NewTimer(d)
}

func (c *armCountingClock) durations() []time.Duration {
	c.mu.Lock()
	defer c.mu.Unlock()
	return slices.Clone(c.armed)
}

// startWakeLoop runs the fixture's pump on a clock of its own, so that the
// timers of the fixture host do not mix into the count.
func startWakeLoop(t *testing.T, f *wakeFixture) *armCountingClock {
	t.Helper()
	clk := &armCountingClock{Fake: clock.NewFake(f.clk.Now())}
	f.wake.deps.Clock = clk
	ctx, cancel := context.WithCancel(t.Context())
	task := supervise.Go(ctx, "test.team-wake", f.wake.loop)
	t.Cleanup(func() {
		cancel()
		testutil.Await(t, task.Done())
	})
	awaitWakeTimer(t, clk)
	return clk
}

func awaitWakeTimer(t *testing.T, clk *armCountingClock) {
	t.Helper()
	testutil.Spin(t, "the wake timer", func() bool { return clk.Pending() > 0 })
}

// assertOnlyHeldRetries steps the clock and requires one timer of the retry
// interval per interval, the first pass included: anything more is a spin.
func assertOnlyHeldRetries(t *testing.T, clk *armCountingClock) {
	t.Helper()
	const steps = 120
	for range steps {
		clk.Advance(time.Second)
		awaitWakeTimer(t, clk)
	}
	want := slices.Repeat([]time.Duration{heldRetryInterval}, 1+steps/int(heldRetryInterval/time.Second))
	if diff := cmp.Diff(want, clk.durations()); diff != "" {
		t.Fatalf("timers armed in %d s (-want +got):\n%s", steps, diff)
	}
}

// closeLead closes the lead's session row the way its actor does.
func closeLead(t *testing.T, f *wakeFixture, team *wakeTeam) {
	t.Helper()
	info, err := f.hp.vendorStore.Snapshot(t.Context(), team.leadSession)
	if err != nil {
		t.Fatalf("Snapshot: %v", err)
	}
	if _, err := f.hp.vendorStore.Append(t.Context(), team.leadSession, info.LastSequence, &vendorstore.Event{
		Type: vendorstore.VendorSessionClosed, CloseReason: string(vendor.CloseHostStop), StopProof: vendorstore.StopProved,
	}); err != nil {
		t.Fatalf("close the session: %v", err)
	}
}

// lateDigest leaves the lead a digest whose window has ended.
func lateDigest(t *testing.T, f *wakeFixture, team *wakeTeam) {
	t.Helper()
	f.endMember(t, team, team.a, failWorktree)
	f.clk.Advance(digestWait + time.Second)
}

func TestHeldMailDoesNotSpinTheWake(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name    string
		aState  string
		hold    func(t *testing.T, f *wakeFixture, team *wakeTeam)
		resumes int
	}{
		{name: "busy recipient", aState: vendorstore.StateReady, hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			lateDigest(t, f, team)
			f.setSessionState(t, team.leadSession, vendorstore.StateRunning)
		}},
		{name: "closed recipient", aState: vendorstore.StateReady, hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			lateDigest(t, f, team)
			closeLead(t, f, team)
		}},
		{name: "locked vault", aState: vendorstore.StateReady, hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			lateDigest(t, f, team)
			locked, err := vault.NewService(t.Context(), vault.NewMemoryKeyringStore(cheapvault.Keyring(t)), ids.NewSequence("wake-vault-"))
			if err != nil {
				t.Fatalf("NewService: %v", err)
			}
			f.wake.deps.Vault = locked
		}},
		// Immediate mail has no window: its age must not choose the timer.
		{name: "immediate mail to a busy recipient", aState: vendorstore.StateReady, hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			f.enqueueMailbox(t, team, team.lead, digestItemPayload(t, team.a))
			f.clk.Advance(digestWait / 3)
			f.setSessionState(t, team.leadSession, vendorstore.StateRunning)
		}},
		{name: "detached recipient in resume backoff", aState: vendorstore.StateDetached, resumes: 1, hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			f.appendTeamEvent(t, team.teamID, &vendorstore.AppendTeamEventInput{
				TaskID: team.b, EventType: vendorstore.EventTaskEnded, Outcome: vendorstore.TaskOutcomeFailed, FailureCode: failWorktree,
				Mailbox: digestItemRows(team.b, team.a, failWorktree),
			})
			f.clk.Advance(digestWait + time.Second)
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			f := newWakeFixture(t)
			team := f.newWakeTeam(t, tc.aState)
			tc.hold(t, f, team)
			assertOnlyHeldRetries(t, startWakeLoop(t, f))
			if got := f.sessions.resumeCount(); got != tc.resumes {
				t.Fatalf("resumes = %d, want %d", got, tc.resumes)
			}
		})
	}
}

// TestRefusedInFlightSendIsRetried pins the send the pacer refuses after the
// pass is over: its claimed rows are not listed while it is in flight and
// their release notifies nothing, so only the retry timer delivers them.
func TestRefusedInFlightSendIsRetried(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	team := f.newWakeTeam(t, vendorstore.StateReady)
	lateDigest(t, f, team)
	f.sessions.deferSend = true

	clk := startWakeLoop(t, f)
	assertOnlyHeldRetries(t, clk)
	f.sessions.mu.Lock()
	deferred := f.sessions.deferred
	f.sessions.deferSend = false
	f.sessions.mu.Unlock()
	if len(deferred) != 1 {
		t.Fatalf("sends in flight = %d, want one", len(deferred))
	}
	deferred[0](vendor.ErrBusy)
	clk.Advance(heldRetryInterval)
	testutil.Spin(t, "the refused digest again", func() bool { return len(f.sentTexts(team.leadSession)) == 2 })
}

// TestFailedMailboxListingIsRetried pins that a store error still arms a
// timer: with none, mail already pending would wait for an unrelated trigger.
func TestFailedMailboxListingIsRetried(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	db, err := storage.Open(t.Context(), migrateddb.Write(t, filepath.Join(t.TempDir(), "broken.db")))
	if err != nil {
		t.Fatal(err)
	}
	broken, err := vendorstore.New(t.Context(), db, f.hp.vault, f.clk, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := broken.Close(); closeErr != nil {
			t.Errorf("close the store: %v", closeErr)
		}
	})
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	f.wake.deps.Store = broken

	assertOnlyHeldRetries(t, startWakeLoop(t, f))
	cancelled, cancel := context.WithCancel(t.Context())
	cancel()
	if at, ok := f.wake.nextPassAt(cancelled, f.clk.Now()); ok {
		t.Fatalf("a stopping loop armed %v", at)
	}
}

// TestOneUnreadableRecipientDoesNotStarveTheOthers pins that the pump goes on
// past a recipient it cannot deliver to and still reports the failure.
func TestOneUnreadableRecipientDoesNotStarveTheOthers(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	team := f.newWakeTeam(t, vendorstore.StateReady)
	// Recipients are listed by task ID, so the unreadable one comes first.
	f.appendTeamEvent(t, team.teamID, &vendorstore.AppendTeamEventInput{
		TaskID: team.b, EventType: vendorstore.EventTaskEnded, Outcome: string(vendorstore.TaskStateCancelled),
		Mailbox: []vendorstore.MailboxEnqueueInput{
			{RecipientTaskID: team.a, Kind: vendorstore.MailboxKindAnswer, Payload: []byte("not json")},
			{RecipientTaskID: team.lead, Kind: vendorstore.MailboxKindAnswer, Payload: digestItemPayload(t, team.a)},
		},
	})
	if err := f.wake.Pump(t.Context()); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("Pump error = %v, want failed_precondition", err)
	}
	if got := len(f.sentTexts(team.leadSession)); got != 1 {
		t.Fatalf("sends to the readable recipient = %d, want one", got)
	}
}

// TestHeldMailIsDeliveredWithoutATrigger pins the retry that replaces the
// spin: a recipient that can take a turn again gets its mail although nothing
// notified the pump.
func TestHeldMailIsDeliveredWithoutATrigger(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	team := f.newWakeTeam(t, vendorstore.StateReady)
	f.endMember(t, team, team.a, failWorktree)
	f.setSessionState(t, team.leadSession, vendorstore.StateRunning)
	f.clk.Advance(digestWait + time.Second)

	clk := startWakeLoop(t, f)
	f.setSessionState(t, team.leadSession, vendorstore.StateReady)
	clk.Advance(heldRetryInterval)
	testutil.Spin(t, "the held digest", func() bool { return len(f.sentTexts(team.leadSession)) == 1 })
}

// TestWakeLoopDeliversAtTheEndOfTheDigestWindow pins that an open window is
// still armed for its end and not for the slower retry of held mail.
func TestWakeLoopDeliversAtTheEndOfTheDigestWindow(t *testing.T) {
	t.Parallel()
	f := newWakeFixture(t)
	team := f.newWakeTeam(t, vendorstore.StateReady)
	f.endMember(t, team, team.a, failWorktree)
	f.clk.Advance(digestWait - time.Second)

	clk := startWakeLoop(t, f)
	clk.Advance(time.Second)
	testutil.Spin(t, "the digest at the window end", func() bool { return len(f.sentTexts(team.leadSession)) == 1 })
}

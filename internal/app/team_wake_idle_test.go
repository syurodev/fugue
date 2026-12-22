package app

// FUG-585: held mail must cost the idle host nothing but a slow retry. The
// tests run the real wake loop on a fake clock and count the timers it arms,
// one for each pass that leaves mail waiting.

import (
	"context"
	"sync/atomic"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/vault"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// armCountingClock is a fake clock that counts the timers armed on it.
type armCountingClock struct {
	*clock.Fake
	arms atomic.Int64
}

func (c *armCountingClock) NewTimer(d time.Duration) clock.Timer {
	c.arms.Add(1)
	return c.Fake.NewTimer(d)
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
	if err := clk.BlockUntilPending(t.Context(), 1); err != nil {
		t.Fatal(err)
	}
}

func TestHeldMailDoesNotSpinTheWake(t *testing.T) {
	t.Parallel()
	const elapsed = 120
	for _, tc := range []struct {
		name string
		hold func(t *testing.T, f *wakeFixture, team *wakeTeam)
	}{
		{name: "busy recipient", hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
			t.Helper()
			f.setSessionState(t, team.leadSession, vendorstore.StateRunning)
		}},
		{name: "closed recipient", hold: func(t *testing.T, f *wakeFixture, team *wakeTeam) {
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
		}},
		{name: "locked vault", hold: func(t *testing.T, f *wakeFixture, _ *wakeTeam) {
			t.Helper()
			locked, err := vault.NewService(t.Context(), vault.NewMemoryKeyringStore(cheapvault.Keyring(t)), ids.NewSequence("wake-vault-"))
			if err != nil {
				t.Fatalf("NewService: %v", err)
			}
			f.wake.deps.Vault = locked
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			f := newWakeFixture(t)
			team := f.newWakeTeam(t, vendorstore.StateReady)
			f.endMember(t, team, team.a, failWorktree)
			tc.hold(t, f, team)
			f.clk.Advance(digestWait + time.Second)

			clk := startWakeLoop(t, f)
			for range elapsed {
				clk.Advance(time.Second)
				awaitWakeTimer(t, clk)
			}
			// The first pass, then one retry per interval.
			want := int64(1 + elapsed/int(heldRetryInterval/time.Second))
			if got := clk.arms.Load(); got != want {
				t.Fatalf("passes that armed a timer in %ds = %d, want %d", elapsed, got, want)
			}
		})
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

package app

import (
	"context"
	"fmt"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const sendCommand = "c-send"

// boundedOps replaces the service's operations with ones on a fake clock and
// reports on the channel each operation bound that has ended.
func boundedOps(t *testing.T, svc *VendorService, clk *clock.Fake) <-chan struct{} {
	t.Helper()
	ended := make(chan struct{}, 64)
	svc.ops = newVendorOps(clk, func(name string, fn func(context.Context) error) *supervise.Task {
		return supervise.Go(t.Context(), name, func(ctx context.Context) error {
			err := fn(ctx)
			if name == "app.vendor-deadline" {
				ended <- struct{}{}
			}
			return err
		})
	})
	return ended
}

// passBound takes the clock past the caller's wait and then past limit, and
// returns once the operation's bound has ended.
func passBound(t *testing.T, clk *clock.Fake, limitEnded <-chan struct{}, first <-chan error, limit func()) {
	t.Helper()
	if err := clk.BlockUntilArmed(t.Context(), VendorAnswerLimit); err != nil {
		t.Fatal(err)
	}
	clk.Advance(VendorAnswerLimit)
	if err := testutil.Await(t, first); errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("first call = %v, want deadline_exceeded", err)
	}
	limit()
	testutil.Await(t, limitEnded)
}

func TestAnAcceptedSendOutlivesItsBoundAndItsRetryReadsIt(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	ended := boundedOps(t, h.svc, h.clock)
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	first := startDelivery(t, h.svc.Send, "c1", promptA)
	testutil.Await(t, entered)
	passBound(t, h.clock, ended, first, func() { h.clock.Advance(VendorInputRunLimit) })
	retry := startDelivery(t, h.svc.Send, "c1", promptA)
	close(gate)
	if err := testutil.Await(t, retry); err != nil {
		t.Fatalf("retry = %v, want the delivery's own outcome", err)
	}
	if got := h.session.sentTexts(); len(got) != 1 {
		t.Fatalf("sent %q, want one copy", got)
	}
}

// A message the actor never took is withdrawn by the bound, and never reaches
// the vendor.
func TestASteerTheActorNeverAcceptedIsWithdrawnByItsBound(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	ended := boundedOps(t, h.svc, h.clock)
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	send := startDelivery(t, h.svc.Send, sendCommand, promptA)
	testutil.Await(t, entered)
	armed := h.clock.Pending()
	steer := startDelivery(t, h.svc.Steer, "c-steer", promptC)
	testutil.Spin(t, "the steer waiting for its operation", func() bool { return h.clock.Pending() >= armed+2 })
	h.clock.Advance(VendorInputRunLimit)
	testutil.Await(t, ended)
	testutil.Await(t, ended)
	if err := testutil.Await(t, steer); err == nil {
		t.Fatal("the steer behind a busy actor succeeded past its bound")
	}
	retry := startDelivery(t, h.svc.Steer, "c-steer", promptC)
	if err := testutil.Await(t, retry); err == nil {
		t.Fatal("the withdrawn steer reads as delivered")
	}
	close(gate)
	// The clock passed the send's wait too; the send itself goes through.
	requireCode(t, testutil.Await(t, send), errcode.DeadlineExceeded)
	if err := h.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: sendCommand, SessionID: queueSessionID, Text: promptA}); err != nil {
		t.Fatalf("send = %v", err)
	}
	if got := h.session.steered.Load(); got != 0 {
		t.Fatalf("the vendor took %d steers, want none", got)
	}
}

func TestAQueuedPromptBehindABusyActorIsReadBackByItsRetry(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: sendCommand, SessionID: queueSessionID, Text: promptA}); err != nil {
		t.Fatal(err)
	}
	// A clock of their own, so only the two operations below have timers on it.
	clk := clock.NewFake(testutil.OSClock().Now())
	boundedOps(t, h.svc, clk)
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.steerGate, h.session.steerEntered = gate, entered
	steer := startDelivery(t, h.svc.Steer, "c-steer", "and this")
	testutil.Await(t, entered)
	queue := func(ctx context.Context, principal string, cmd VendorInput) error {
		_, err := h.svc.QueuePrompt(ctx, principal, cmd)
		return err
	}
	first := startDelivery(t, queue, "c-queue", promptC)
	testutil.Spin(t, "the queued prompt waiting", func() bool { return clk.Pending() >= 4 })
	clk.Advance(VendorAnswerLimit)
	if err := testutil.Await(t, first); errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("queue = %v, want deadline_exceeded", err)
	}
	retry := startDelivery(t, queue, "c-queue", promptC)
	// The steer's own wait is as long as the queue's, so it ran out too.
	requireCode(t, testutil.Await(t, steer), errcode.DeadlineExceeded)
	close(gate)
	if err := testutil.Await(t, retry); err != nil {
		t.Fatalf("retry = %v, want queued", err)
	}
}

func TestASteerTheClosedSessionDidNotTakeIsRefused(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: sendCommand, SessionID: queueSessionID, Text: promptA}); err != nil {
		t.Fatal(err)
	}
	h.session.steerErr = vendor.ErrSessionClosed
	if err := h.svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: "c-steer", SessionID: queueSessionID, Text: promptC}); err == nil {
		t.Fatal("a steer the closed session never took reads as delivered")
	}
}

func TestAMessageDoesNotReachTheVendorAfterTheVaultLocks(t *testing.T) {
	t.Parallel()
	port := newHeldSnapshots()
	h := newQueueHarnessWith(t, &vendor.Capability{}, port)
	send := startDelivery(t, h.svc.Send, sendCommand, promptA)
	testutil.Await(t, port.entered)
	h.vault.locked.Store(true)
	close(port.release)
	requireCode(t, testutil.Await(t, send), errcode.VendorVaultLocked)
	if got := h.session.sentTexts(); len(got) != 0 {
		t.Fatalf("sent %q after the vault locked", got)
	}
}

func TestASteerBehindABusyActorIsRefusedOnceTheVaultLocks(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	send := startDelivery(t, h.svc.Send, sendCommand, promptA)
	testutil.Await(t, entered)
	armed := h.clock.Pending()
	steer := startDelivery(t, h.svc.Steer, "c-steer", promptC)
	testutil.Spin(t, "the steer waiting for its operation", func() bool { return h.clock.Pending() >= armed+2 })
	h.vault.locked.Store(true)
	close(gate)
	if err := testutil.Await(t, send); err != nil {
		t.Fatalf("send = %v", err)
	}
	requireCode(t, testutil.Await(t, steer), errcode.VendorVaultLocked)
	if got := h.session.steered.Load(); got != 0 {
		t.Fatalf("the vendor took %d steers after the vault locked", got)
	}
}

// heldStore holds the next create or append until release is closed.
type heldStore struct {
	vendorSessionStore
	armed            atomic.Bool
	entered, release chan struct{}
}

func holdStore(svc *VendorService) *heldStore {
	s := &heldStore{vendorSessionStore: svc.sessions.deps.Store, entered: make(chan struct{}), release: make(chan struct{})}
	svc.sessions.deps.Store = s
	return s
}

func (s *heldStore) hold() {
	if s.armed.CompareAndSwap(true, false) {
		close(s.entered)
		<-s.release
	}
}

func (s *heldStore) CreateSession(ctx context.Context, info *vendorstore.Session) error {
	s.hold()
	if err := s.vendorSessionStore.CreateSession(ctx, info); err != nil {
		return fmt.Errorf("held create: %w", err)
	}
	return nil
}

func (s *heldStore) Append(ctx context.Context, sessionID string, after int64, event *vendorstore.Event) (int64, error) {
	s.hold()
	next, err := s.vendorSessionStore.Append(ctx, sessionID, after, event)
	if err != nil {
		return next, fmt.Errorf("held append: %w", err)
	}
	return next, nil
}

func TestAStartThatPassesItsBoundWhileTheSessionIsMadeSucceeds(t *testing.T) {
	t.Parallel()
	f := newVendorServiceFixture(t)
	clk := clock.NewFake(testutil.OSClock().Now())
	ended := boundedOps(t, f.svc, clk)
	store := holdStore(f.svc)
	store.armed.Store(true)
	var id atomic.Value
	start := func(ctx context.Context, principal string, cmd VendorInput) error {
		view, err := f.svc.Start(ctx, principal, &StartVendorSession{CommandID: cmd.CommandID, Vendor: VendorClaude, WorkspaceID: f.ws})
		if err == nil {
			id.Store(view.ID)
		}
		return err
	}
	first := startDelivery(t, start, "c-start", "")
	testutil.Await(t, store.entered)
	passBound(t, clk, ended, first, func() { clk.Advance(VendorSpawnLimit) })
	retry := startDelivery(t, start, "c-start", "")
	close(store.release)
	if err := testutil.Await(t, retry); err != nil {
		t.Fatalf("retry = %v, want the started session", err)
	}
	sessionID, ok := id.Load().(string)
	if !ok {
		t.Fatal("the retry named no session")
	}
	view, err := f.svc.view(t.Context(), sessionID)
	if err != nil || strings.EqualFold(view.State, string(vendorstore.StateStarting)) {
		t.Fatalf("state = %v, %v, want past starting", view.State, err)
	}
}

// Resume, and a send that resumes a stopped session, answer before the
// client's call timeout and are read back by their retry.
func TestAResumeAndASendToAStoppedSessionAreReadBackByTheirRetry(t *testing.T) {
	t.Parallel()
	for name, first := range map[string]func(*VendorService) func(context.Context, string, VendorInput) error{
		"resume": func(svc *VendorService) func(context.Context, string, VendorInput) error {
			return func(ctx context.Context, principal string, cmd VendorInput) error {
				_, err := svc.Resume(ctx, principal, &ResumeVendorSession{CommandID: cmd.CommandID, SessionID: cmd.SessionID})
				return err
			}
		},
		"send": func(svc *VendorService) func(context.Context, string, VendorInput) error { return svc.Send },
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			f := newVendorServiceFixture(t)
			view := f.start(t, "c-start")
			if _, err := f.svc.Close(t.Context(), testAppPrincipal, VendorStop{CommandID: "c-close", SessionID: view.ID}); err != nil {
				t.Fatal(err)
			}
			testutil.Spin(t, "the actor gone", func() bool { return f.svc.sessions.actor(view.ID) == nil })
			clk := clock.NewFake(testutil.OSClock().Now())
			ended := boundedOps(t, f.svc, clk)
			store := holdStore(f.svc)
			store.armed.Store(true)
			call := func() <-chan error {
				out := make(chan error, 1)
				supervise.Go(t.Context(), "test-stopped-"+name, func(ctx context.Context) error {
					out <- first(f.svc)(ctx, testAppPrincipal, VendorInput{CommandID: "c-1", SessionID: view.ID, Text: promptA})
					return nil
				})
				return out
			}
			one := call()
			testutil.Await(t, store.entered)
			limit := VendorInputRunLimit
			passBound(t, clk, ended, one, func() { clk.Advance(limit) })
			retry := call()
			close(store.release)
			err := testutil.Await(t, retry)
			// The bound passed before the actor had the send, so it is withdrawn:
			// the retry says so and the vendor took nothing. The resume the
			// actor had accepted is finished either way.
			requireRetryOutcome(t, name == "send", err)
			testutil.Spin(t, "the session running again", func() bool {
				now, viewErr := f.svc.view(t.Context(), view.ID)
				return viewErr == nil && !isStoppedState(now.State)
			})
			requireNoUserMessage(t, f, view.ID)
		})
	}
}

// A vendor that never answers a delivery would hold the actor for good: past
// the delivery limit the session is stopped, and every retry reads that.
func TestADeliveryTheVendorNeverAnswersStopsTheSession(t *testing.T) {
	t.Parallel()
	for _, kind := range []string{vendorOpSend, vendorOpSteer} {
		t.Run(kind, func(t *testing.T) {
			t.Parallel()
			h := newQueueHarness(t, &vendor.Capability{})
			deliver, entered := silentVendor(t, h, kind)
			first := startDelivery(t, deliver, "c-silent", promptC)
			testutil.Await(t, entered)
			if err := h.clock.BlockUntilArmed(t.Context(), VendorDeliveryLimit); err != nil {
				t.Fatal(err)
			}
			if err := h.clock.BlockUntilArmed(t.Context(), VendorAnswerLimit); err != nil {
				t.Fatal(err)
			}
			h.clock.Advance(VendorAnswerLimit)
			requireCode(t, testutil.Await(t, first), errcode.DeadlineExceeded)
			h.clock.Advance(VendorDeliveryLimit)
			requireCode(t, testutil.Await(t, startDelivery(t, deliver, "c-silent", promptC)), errcode.VendorDeliveryUnknown)
			testutil.Spin(t, "the actor gone", func() bool { return h.svc.sessions.actor(queueSessionID) == nil })
			view, err := h.svc.view(t.Context(), queueSessionID)
			if err != nil || !isStoppedState(view.State) {
				t.Fatalf("state = %v, %v, want stopped", view.State, err)
			}
		})
	}
}

// requireRetryOutcome reads what a retry says after the bound passed: a
// withdrawn send is canceled, an accepted resume succeeded.
func requireRetryOutcome(t *testing.T, withdrawn bool, err error) {
	t.Helper()
	if withdrawn {
		requireCode(t, err, errcode.Canceled)
		return
	}
	if err != nil {
		t.Fatalf("retry = %v, want done", err)
	}
}

func requireNoUserMessage(t *testing.T, f *vendorServiceFixture, sessionID string) {
	t.Helper()
	entries, _, err := f.rt.transcripts.TranscriptPage(t.Context(), TranscriptPageParams{Session: sessionID, Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	for i := range entries {
		if entries[i].Kind == transcript.UserMessage {
			t.Fatal("the withdrawn send reached the vendor")
		}
	}
}

// silentVendor makes the vendor never answer the delivery of the given kind,
// and returns that delivery with the signal that the vendor has it.
func silentVendor(t *testing.T, h *queueHarness, kind string) (func(context.Context, string, VendorInput) error, <-chan struct{}) {
	t.Helper()
	gate, entered := make(chan struct{}), make(chan struct{})
	if kind == vendorOpSend {
		h.session.gate, h.session.entered = gate, entered
		return h.svc.Send, entered
	}
	if err := h.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: sendCommand, SessionID: queueSessionID, Text: promptA}); err != nil {
		t.Fatal(err)
	}
	h.session.steerGate, h.session.steerEntered = gate, entered
	return h.svc.Steer, entered
}

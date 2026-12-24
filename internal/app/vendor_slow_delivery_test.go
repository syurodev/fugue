package app

import (
	"context"
	"fmt"
	"runtime/pprof"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
)

// slowDelivery is longer than the unary limit and shorter than the snapshot cap.
const slowDelivery = 8 * time.Second

// heldSnapshots holds the first start snapshot until release is closed, like a
// snapshot of a large working tree.
type heldSnapshots struct {
	noopSnapshotLifecycle
	entered, release chan struct{}
}

func newHeldSnapshots() *heldSnapshots {
	return &heldSnapshots{entered: make(chan struct{}), release: make(chan struct{})}
}

func (s *heldSnapshots) Begin(ctx context.Context, _, workDir string) (TurnSnapshot, error) {
	select {
	case <-s.release:
	default:
		close(s.entered)
		select {
		case <-s.release:
		case <-ctx.Done():
			return TurnSnapshot{}, fmt.Errorf("held begin: %w", ctx.Err())
		}
	}
	return TurnSnapshot{ID: "snap", WorkDir: workDir}, nil
}

func (*heldSnapshots) End(context.Context, TurnSnapshot) (TurnChanges, error) {
	return TurnChanges{}, nil
}

func startDelivery(t *testing.T, call func(context.Context, string, VendorInput) error, id, text string) <-chan error {
	t.Helper()
	out := make(chan error, 1)
	supervise.Go(t.Context(), "test-delivery-"+id, func(ctx context.Context) error {
		// The label is inherited by the goroutine of the delivery's operation.
		pprof.Do(ctx, pprof.Labels(deliveryLabel, t.Name()+id), func(ctx context.Context) {
			out <- call(ctx, testAppPrincipal, VendorInput{CommandID: id, SessionID: queueSessionID, Text: text})
		})
		return nil
	})
	return out
}

const deliveryLabel = "delivery"

// awaitBlockedOnActor waits until the delivery's operation is blocked handing
// its command to the busy actor, which is when its actor wait is being timed.
func awaitBlockedOnActor(t *testing.T, id string) {
	t.Helper()
	testutil.Spin(t, "the delivery blocked on the actor", func() bool {
		return blockedIn(t, t.Name()+id, "(*vendorSessionActor).submit+")
	})
}

// blockedIn reports a goroutine of this delivery label that is blocked in the
// function itself, not in something it calls.
func blockedIn(t *testing.T, delivery, function string) bool {
	t.Helper()
	label := fmt.Sprintf("%q:%q", deliveryLabel, delivery)
	var profile strings.Builder
	if err := pprof.Lookup("goroutine").WriteTo(&profile, 1); err != nil {
		t.Fatal(err)
	}
	for block := range strings.SplitSeq(profile.String(), "\n\n") {
		_, stack, labelled := strings.Cut(block, label)
		_, frames, _ := strings.Cut(stack, "\n")
		top, _, _ := strings.Cut(frames, "\n")
		if labelled && strings.Contains(top, function) {
			return true
		}
	}
	return false
}

// TestASendAndASteerBehindASlowStartSnapshotStillSucceed: the send waits for
// its start snapshot and the steer waits for the actor; neither is refused.
func TestASendAndASteerBehindASlowStartSnapshotStillSucceed(t *testing.T) {
	t.Parallel()
	port := newHeldSnapshots()
	h := newQueueHarnessWith(t, &vendor.Capability{}, port)
	send := startDelivery(t, h.svc.Send, "c-send", queueSecret)
	testutil.Await(t, port.entered)
	if err := h.clock.BlockUntilArmed(t.Context(), VendorAnswerLimit); err != nil {
		t.Fatal(err)
	}
	steer := startDelivery(t, h.svc.Steer, "c-steer", "and this")
	awaitBlockedOnActor(t, "c-steer")
	h.clock.Advance(slowDelivery)
	close(port.release)
	if err := testutil.Await(t, send); err != nil {
		t.Fatalf("send = %v, want delivered", err)
	}
	if err := testutil.Await(t, steer); err != nil {
		t.Fatalf("steer = %v, want delivered", err)
	}
	logs := h.logs.String()
	for _, want := range []string{
		"the turn start snapshot was taken", "a slow vendor input delivery finished", "elapsed_ms=8000",
		"snapshot_ms=8000", "actor_wait_ms=8000", "delivered=true", "a slow vendor session step finished", "step=send",
	} {
		if !strings.Contains(logs, want) {
			t.Fatalf("the logs miss %q: %s", want, logs)
		}
	}
	if strings.Contains(logs, queueSecret) {
		t.Fatal("the logs carry the prompt")
	}
}

// TestASendSlowerThanTheAnswerWaitIsReadBackByItsRetry: the caller is told the
// operation still runs, and the retry under the same command id reads the real
// outcome without a second copy.
func TestASendSlowerThanTheAnswerWaitIsReadBackByItsRetry(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	first := startDelivery(t, h.svc.Send, "c1", promptA)
	testutil.Await(t, entered)
	if err := h.clock.BlockUntilArmed(t.Context(), VendorAnswerLimit); err != nil {
		t.Fatal(err)
	}
	h.clock.Advance(VendorAnswerLimit)
	if err := testutil.Await(t, first); errcode.CodeOf(err) != errcode.DeadlineExceeded {
		t.Fatalf("first send = %v, want deadline_exceeded", err)
	}
	retry := startDelivery(t, h.svc.Send, "c1", promptA)
	close(gate)
	if err := testutil.Await(t, retry); err != nil {
		t.Fatalf("retry = %v, want the delivery's own outcome", err)
	}
	if got := h.session.sentTexts(); len(got) != 1 {
		t.Fatalf("sent %q, want one copy", got)
	}
}

// TestAQueuedPromptBehindASlowStartSnapshotIsStillSent: no bound of the drain's own
// cuts it short.
func TestAQueuedPromptBehindASlowStartSnapshotIsStillSent(t *testing.T) {
	t.Parallel()
	port := newHeldSnapshots()
	close(port.release)
	h := newQueueHarnessWith(t, &vendor.Capability{}, port)
	if err := testutil.Await(t, startDelivery(t, h.svc.Send, "c-send", promptA)); err != nil {
		t.Fatal(err)
	}
	h.queue(t, "c1", promptC)
	// The next start snapshot is the drain's.
	port.entered, port.release = make(chan struct{}), make(chan struct{})
	h.endTurn(1, claude.OutcomeCompleted)
	testutil.Await(t, port.entered)
	if err := h.clock.BlockUntilArmed(t.Context(), TurnSnapshotCap); err != nil {
		t.Fatal(err)
	}
	h.clock.Advance(slowDelivery)
	close(port.release)
	h.awaitSent(t, 2)
}

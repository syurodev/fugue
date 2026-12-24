package app

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
)

const (
	noticeRefused  = "1 queued message was not sent: the vendor refused it."
	noticeAllDrop  = "2 queued messages were not sent: the session could not take it."
	noticeVault    = "2 queued messages were not sent: the vault is locked."
	noticeTimeout  = "The vendor did not answer in time. One queued message may have been sent; 1 more was not."
	queueNoticeMsg = "the notice must not carry a prompt"
)

func (h *queueHarness) startTurn(t *testing.T) {
	t.Helper()
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: promptA}); err != nil {
		t.Fatal(err)
	}
}

func (h *queueHarness) awaitNotice(t *testing.T, want string) {
	t.Helper()
	awaitActor(t, func() bool { return h.svc.sessions.prompts.Notice(queueSessionID) == want })
}

func TestARefusedQueuedPromptIsDroppedAloneAndTheRestStillSend(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.session.fail = map[string]error{queueSecret: errcode.New(errcode.InvalidArgument, "refused")}
	h.startTurn(t)
	h.queue(t, "c1", queueSecret)
	h.queue(t, "c2", promptC)
	h.endTurn(1, claude.OutcomeCompleted)
	h.awaitSent(t, 2)
	h.awaitNotice(t, noticeRefused)
	if got := h.session.sentTexts(); got[1] != promptC || len(h.queued()) != 0 {
		t.Fatalf("sent %q, queue %v; want the second prompt sent and nothing held", got, h.queued())
	}
	if strings.Contains(h.logs.String(), queueSecret) || strings.Contains(h.svc.sessions.prompts.Notice(queueSessionID), queueSecret) {
		t.Fatal(queueNoticeMsg)
	}
}

func TestASessionLevelFailureAtTheDrainDropsTheWholeQueueWithANotice(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.session.fail = map[string]error{queueSecret: errcode.New(errcode.Unavailable, "down")}
	h.startTurn(t)
	h.queue(t, "c1", queueSecret)
	h.queue(t, "c2", promptC)
	h.endTurn(1, claude.OutcomeCompleted)
	h.awaitNotice(t, noticeAllDrop)
	if got := h.session.sentTexts(); len(got) != 1 || len(h.queued()) != 0 {
		t.Fatalf("sent %q, queue %v; want only prompt-a and nothing held", got, h.queued())
	}
	if got := h.logs.String(); strings.Contains(got, queueSecret) || !strings.Contains(got, "queued prompt could not be sent") {
		t.Fatalf("the drain failure must log its code and no prompt: %s", got)
	}
}

func TestALockedVaultAtTheDrainDropsTheQueueWithANotice(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	h.queue(t, "c1", "one")
	h.queue(t, "c2", "two")
	h.vault.locked.Store(true)
	h.endTurn(1, claude.OutcomeCompleted)
	h.awaitNotice(t, noticeVault)
	if got := h.session.sentTexts(); len(got) != 1 || len(h.queued()) != 0 {
		t.Fatalf("sent %q, queue %v; want nothing sent into a locked vault", got, h.queued())
	}
}

func TestADrainedSendThatNeverAnswersEndsAtItsLimit(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.session.wedge = map[string]bool{"stuck": true}
	h.startTurn(t)
	h.queue(t, "c1", "stuck")
	h.queue(t, "c2", "behind it")
	h.endTurn(1, claude.OutcomeCompleted)
	awaitActor(t, func() bool {
		h.clock.Advance(VendorDeliveryLimit)
		return h.svc.sessions.prompts.Notice(queueSessionID) == noticeTimeout
	})
}

func TestAStoppedTurnLeavesANoticeAndAnAddClearsIt(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	h.queue(t, "c1", "never sent")
	h.endTurn(1, claude.OutcomeFailed)
	h.awaitNotice(t, "1 queued message was not sent: the turn failed.")
	v, err := h.svc.ComposerState(t.Context(), testAppPrincipal, queueSessionID, nil)
	if err != nil || v.QueueNotice == "" {
		t.Fatalf("ComposerState notice = %q, %v; want the host's line", v.QueueNotice, err)
	}
	h.startTurnAgain(t)
	h.queue(t, "c2", "again")
	if got := h.svc.sessions.prompts.Notice(queueSessionID); got != "" {
		t.Fatalf("notice %q after queueing again, want none", got)
	}
}

func (h *queueHarness) startTurnAgain(t *testing.T) {
	t.Helper()
	if err := h.svc.sessions.Send(t.Context(), queueSessionID, vendor.Input{Text: "next"}); err != nil {
		t.Fatal(err)
	}
}

// A close with no turn running appends no turn end, so only the actor's exit
// drops what the queue holds.
func TestEndingTheSessionDropsTheQueueWithANotice(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	if err := h.svc.sessions.prompts.Add(queueSessionID, &queuedPrompt{view: QueuedPromptView{ID: "held", Preview: "held"}}); err != nil {
		t.Fatal(err)
	}
	if err := h.svc.sessions.Close(t.Context(), queueSessionID, vendor.CloseUserRequest); err != nil {
		t.Fatal(err)
	}
	h.awaitNotice(t, "1 queued message was not sent: the session ended.")
	if len(h.queued()) != 0 {
		t.Fatalf("queue %v after the session ended, want none", h.queued())
	}
}

func TestACancelThatLosesTheRaceToTheDrainSaysSo(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	p := h.queue(t, "c1", "going")
	h.endTurn(1, claude.OutcomeCompleted)
	h.awaitSent(t, 2)
	res, err := h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "late", queueSessionID, p.ID)
	if err != nil || res.Cancelled != 0 || res.Message != "That message was already sent." {
		t.Fatalf("late cancel = %+v, %v; want 0 and the host's line", res, err)
	}
}

func TestACancelRetryWithTheSameCommandIdDropsNothingNew(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	h.queue(t, "c1", "first")
	first, err := h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "same", queueSessionID, "")
	if err != nil || first.Cancelled != 1 {
		t.Fatalf("first cancel = %+v, %v", first, err)
	}
	h.queue(t, "c2", "after")
	retry, err := h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "same", queueSessionID, "")
	if err != nil || retry != first || len(h.queued()) != 1 {
		t.Fatalf("retry = %+v, %v, queue %v; want the first answer and the later prompt kept", retry, err, h.queued())
	}
	_, err = h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "same", queueSessionID, "other")
	requireCode(t, err, errcode.VendorCommandConflict)
}

func TestACancelDismissesTheNotice(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.svc.sessions.prompts.SetNotice(queueSessionID, "x")
	if _, err := h.svc.CancelQueuedPrompts(t.Context(), testAppPrincipal, "d", queueSessionID, ""); err != nil {
		t.Fatal(err)
	}
	if got := h.svc.sessions.prompts.Notice(queueSessionID); got != "" {
		t.Fatalf("notice %q after Cancel all, want none", got)
	}
}

func TestAnAttachmentTheVendorCannotTakeIsRefusedAtQueueTime(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	_, err := h.svc.QueuePrompt(t.Context(), testAppPrincipal, VendorInput{
		CommandID: "img", SessionID: queueSessionID, Text: "look",
		Attachments: []VendorAttachment{{Name: "a.png", MediaType: cmpPNG, Data: []byte("x")}},
	})
	requireCode(t, err, errcode.VendorUnsupported)
	if len(h.queued()) != 0 {
		t.Fatalf("queue %v, want the refused prompt not held", h.queued())
	}
}

func TestTheQueueHoldsAByteBudgetPerSessionAndPerHost(t *testing.T) {
	t.Parallel()
	q := newPromptQueue()
	big := func(n int) *queuedPrompt { return &queuedPrompt{view: QueuedPromptView{ID: "p"}, bytes: n} }
	if err := q.Add("s1", big(maxQueuedBytesPerSession)); err != nil {
		t.Fatal(err)
	}
	requireCode(t, q.Add("s1", big(1)), errcode.VendorCapacity)
	for i := 2; i <= maxQueuedBytesPerHost/maxQueuedBytesPerSession; i++ {
		if err := q.Add("s"+string(rune('0'+i)), big(maxQueuedBytesPerSession)); err != nil {
			t.Fatalf("session %d: %v", i, err)
		}
	}
	requireCode(t, q.Add("other", big(1)), errcode.VendorCapacity)
	if _, ok := q.Next("s1"); !ok {
		t.Fatal("Next found nothing")
	}
	if err := q.Add("other", big(1)); err != nil {
		t.Fatalf("a drained prompt must free the host budget: %v", err)
	}
	if got := q.Cancel("s2", ""); got != 1 {
		t.Fatalf("Cancel = %d", got)
	}
	if err := q.Add("s2", big(maxQueuedBytesPerSession)); err != nil {
		t.Fatalf("a cancelled prompt must free the budget: %v", err)
	}
}

// A slow vendor call of a drained prompt is not cut short by the snapshot's
// bound: the turn it starts is recorded and nothing is reported as dropped.
func TestADrainedSendTheVendorTakesLateIsStillRecorded(t *testing.T) {
	t.Parallel()
	h := newQueueHarness(t, &vendor.Capability{})
	h.startTurn(t)
	h.queue(t, "c1", "slow one")
	gate, entered := make(chan struct{}), make(chan struct{})
	h.session.gate, h.session.entered = gate, entered
	h.endTurn(1, claude.OutcomeCompleted)
	testutil.Await(t, entered)
	h.clock.Advance(TurnSnapshotCap + VendorUnaryLimit)
	close(gate)
	// The actor takes a steer after the drain, and only into a recorded turn.
	if err := h.svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: "c2", SessionID: queueSessionID, Text: promptC}); err != nil {
		t.Fatalf("Steer into the drained turn: %v", err)
	}
	if notice := h.svc.sessions.prompts.Notice(queueSessionID); notice != "" {
		t.Fatalf("notice = %q, want none", notice)
	}
}

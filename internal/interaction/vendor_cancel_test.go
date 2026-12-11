package interaction

import (
	"testing"
)

const testClientRef = "app/conn-7/pid-4242"

// FUG-260: a vendor that withdraws a pending request closes only that
// request, and the ticket remembers which client answered.

func TestCancelVendorRequestClosesOnlyTheMatchingPendingRequest(t *testing.T) {
	t.Parallel()
	owner, _, _, _ := newTestOwner(t)
	target := mustEnsure(t, owner, relayedSpec(t, "turn-1", "req-withdrawn"))
	other := mustEnsure(t, owner, relayedSpec(t, "turn-1", "req-other"))

	if got := owner.CancelVendorRequest("another-session", "req-withdrawn"); got != nil {
		t.Fatalf("a request of another session was closed: %+v", got)
	}
	closed := owner.CancelVendorRequest(testSessionID, "req-withdrawn")
	if closed == nil || closed.RequestID != target.RequestID || closed.Outcome != OutcomeCancelled || closed.TurnCancelled {
		t.Fatalf("closed ticket = %+v, want the withdrawn request cancelled without a turn cancel", closed)
	}
	if again := owner.CancelVendorRequest(testSessionID, "req-withdrawn"); again != nil {
		t.Fatalf("a resolved request was closed twice: %+v", again)
	}
	pending := owner.Pending()
	if len(pending) != 1 || pending[0].RequestID != other.RequestID {
		t.Fatalf("pending after the cancel = %+v, want only the other request", pending)
	}
	if _, err := owner.Answer(&Decision{Incarnation: owner.Incarnation(), RequestID: target.RequestID, Outcome: OutcomeAnswered, OptionID: vendorOptionAllow}); err == nil {
		t.Fatal("a withdrawn request accepted an answer")
	}
}

func TestAnswerRecordsWhichClientAnswered(t *testing.T) {
	t.Parallel()
	owner, _, _, _ := newTestOwner(t)
	ticket := mustEnsure(t, owner, relayedSpec(t, "turn-1", "req-1"))
	answered := mustAnswer(t, owner, &Decision{
		Incarnation: owner.Incarnation(), RequestID: ticket.RequestID, Outcome: OutcomeAnswered,
		OptionID: vendorOptionAllow, AnsweredBy: testClientRef,
	})
	if answered.AnsweredBy != testClientRef {
		t.Fatalf("AnsweredBy = %q", answered.AnsweredBy)
	}
	delivered, err := owner.TakeRelayed(ticket.OperationID)
	if err != nil {
		t.Fatal(err)
	}
	if delivered.AnsweredBy != testClientRef {
		t.Fatalf("delivered AnsweredBy = %q, want it carried to the relay", delivered.AnsweredBy)
	}
}

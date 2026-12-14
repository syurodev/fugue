package app

import (
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

// FUG-333: the spec of a resume carries the subagents the session stored, so
// the adapter can reopen one the lead resumes with SendMessage after a restart.
func TestResumeSpecCarriesTheStoredSubagents(t *testing.T) {
	t.Parallel()
	f := newResumeFixture(t, withTestAdapter(newActorTestSession()))
	f.seed(t, vendorstore.StateDetached, "", "", testResumeHandleUUID)
	if err := f.service.RegisterSession(resumeClosedID); err != nil {
		t.Fatal(err)
	}
	if _, err := f.store.Append(t.Context(), resumeClosedID, 1, &vendorstore.Event{
		Type: vendorstore.VendorTurnStarted, TurnID: testTurn, State: vendorstore.StateRunning,
	}); err != nil {
		t.Fatal(err)
	}
	item := subagentTestItem("sub-1", "task-1")
	item.SessionID = resumeClosedID
	if err := f.service.RecordItem(t.Context(), resumeClosedID, 2, &item, nil); err != nil {
		t.Fatal(err)
	}

	if _, err := f.store.Append(t.Context(), resumeClosedID, 3, &vendorstore.Event{
		Type: vendorstore.VendorSessionStateChanged, State: vendorstore.StateDetached,
	}); err != nil {
		t.Fatal(err)
	}

	if err := f.resume(t.Context()); err != nil {
		t.Fatalf("Resume: %v", err)
	}
	spec := <-f.started
	if len(spec.Subagents) != 1 || spec.Subagents[0].ID != "sub-1" || spec.Subagents[0].Kind != transcript.Subagent {
		t.Fatalf("spec subagents = %+v, want the stored subagent", spec.Subagents)
	}
	mustCloseActorSessions(t, f.manager)
}

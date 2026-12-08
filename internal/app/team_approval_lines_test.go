package app

import (
	"encoding/json"
	"errors"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	relayedTestTurn   = "turn-1"
	relayedTestVendor = "ask-Bash"
)

func relayedConfirmSpec(t *testing.T, sessionID string) *interaction.Spec {
	t.Helper()
	opID, err := interaction.VendorOperationKey(sessionID, relayedTestTurn, relayedTestVendor)
	if err != nil {
		t.Fatal(err)
	}
	return &interaction.Spec{
		OperationID: opID,
		Kind:        interaction.KindConfirm,
		Summary:     "SECRET-SUMMARY run the tool rm -rf",
		Detail:      "SECRET-DETAIL rm -rf /",
		Relayed:     true,
		Options:     []interaction.Option{{ID: claudeOptionAllow, Label: claudeOptionAllow}, {ID: claudeOptionDeny, Label: claudeOptionDeny}},
		Binding:     interaction.Binding{SessionID: sessionID, TurnID: relayedTestTurn, VendorRequestID: relayedTestVendor},
	}
}

// TestRelayedVendorApprovalRecordsBothReferenceLines is the FUG-234 row: a
// relayed Claude can_use_tool ticket binds only the session, the turn and the
// vendor request ID (no Fugue tool name). Its requested and resolved lines
// land in the team log with a tool label and no vendor content, even when the
// relay takes the ticket out of the owner before the line is written.
func TestRelayedVendorApprovalRecordsBothReferenceLines(t *testing.T) {
	t.Parallel()
	f := newChannelFixture(t)
	f.rt.RegisterTeamChannel(f.teamID)

	spec := relayedConfirmSpec(t, f.aBinding.SessionID)
	ticket, err := f.rt.interactions.Ensure(spec)
	if err != nil {
		t.Fatal(err)
	}
	testutil.Poll(t, "the requested reference line", func() bool { return len(f.approvalLines(t)) == 1 })

	if _, err = f.rt.AnswerInteraction(t.Context(), &AnswerInteractionCommand{
		CommandID: "relayed-approve", Principal: testAppPrincipal,
		Incarnation: f.rt.interactions.Incarnation(),
		RequestID:   ticket.RequestID, Outcome: OutcomeAnswered, OptionID: claudeOptionDeny,
	}); err != nil {
		t.Fatal(err)
	}
	if _, err = f.rt.interactions.TakeRelayed(spec.OperationID); err != nil {
		t.Fatal(err)
	}
	testutil.Poll(t, "the resolved reference line", func() bool { return len(f.approvalLines(t)) == 2 })

	for i, line := range f.approvalLines(t) {
		raw, openErr := f.hp.vendorStore.OpenTeamEventPayload(t.Context(), f.teamID, line.SourceSeq)
		if openErr != nil {
			t.Fatal(openErr)
		}
		var ref taskApprovalRefPayload
		if jsonErr := json.Unmarshal(raw, &ref); jsonErr != nil {
			t.Fatal(jsonErr)
		}
		if ref.RequestID != ticket.RequestID || ref.Tool != relayedApprovalTool {
			t.Fatalf("line %d reference = %+v, want the request ID and the %q label", i, ref, relayedApprovalTool)
		}
		assertNoApprovalContent(t, raw)
	}
}

// TestResolvedApprovalEventCarriesTheRequestedTicket covers the lost resolved
// line: the relay takes a resolved ticket out of the owner at once, so the
// hook must get the binding with the event instead of looking it up later.
func TestResolvedApprovalEventCarriesTheRequestedTicket(t *testing.T) {
	t.Parallel()
	svc, _ := newTestInteractionService(t, nil)
	var mu sync.Mutex
	var seen []interaction.LifecycleEvent
	svc.SetTeamApprovalObserver(func(ev interaction.LifecycleEvent) {
		mu.Lock()
		defer mu.Unlock()
		seen = append(seen, ev)
	})

	spec := relayedConfirmSpec(t, "sess-relayed")
	ticket := mustEnsure(t, svc, spec)
	if _, err := svc.owner.Answer(&interaction.Decision{RequestID: ticket.RequestID, Outcome: interaction.OutcomeAnswered, OptionID: claudeOptionDeny}); err != nil {
		t.Fatal(err)
	}
	if _, err := svc.TakeRelayed(spec.OperationID); err != nil {
		t.Fatal(err)
	}

	mu.Lock()
	defer mu.Unlock()
	if len(seen) != 2 || seen[1].Kind != interaction.EventResolved {
		t.Fatalf("lifecycle events = %+v, want requested then resolved", seen)
	}
	if got := seen[1].Ticket; got == nil || got.Binding.SessionID != "sess-relayed" || !got.Relayed {
		t.Fatalf("resolved event ticket = %+v, want the requested relayed ticket", got)
	}
	if len(svc.approvalTickets) != 0 {
		t.Fatalf("held tickets = %d, want none after the resolve", len(svc.approvalTickets))
	}
}

// TestApprovalLineNeverAppendsAtAnUnreadableSequence covers the masked
// failure: a team whose sequence cannot be read used to be appended to with
// the placeholder sequence 0, which the store rejects as invalid_argument and
// which hid the real cause.
func TestApprovalLineNeverAppendsAtAnUnreadableSequence(t *testing.T) {
	t.Parallel()
	f := newChannelFixture(t)
	in := &vendorstore.AppendTeamEventInput{EventID: "ref-1", TaskID: f.memAID, EventType: vendorstore.EventTaskApprovalRequested}

	err := f.rt.teamTasks.appendWithRetry(t.Context(), "no-such-team", in)
	if got := errcode.CodeOf(err); got != errcode.NotFound {
		t.Fatalf("append to a vanished team = %v (%s), want %s", err, got, errcode.NotFound)
	}

	_, propBytes, spec := channelFixturePayloads(t)
	if _, _, createErr := f.hp.vendorStore.CreateTeam(t.Context(), &vendorstore.NewTeamInput{
		TeamID: "still-proposed", WorkspaceID: f.wsID, SessionID: f.session.ID,
		ProposedEventID: "sp-prop", ProposedPayload: propBytes,
		Tasks: []vendorstore.NewTaskInput{
			{TaskID: "sp-lead", HierarchyRole: vendorstore.RoleLead, CatalogRole: teamTestRole, Deliverable: vendorstore.DeliverableReport, CreatedEventID: "sp-c1", ProtectedSpec: spec},
		},
	}); createErr != nil {
		t.Fatal(createErr)
	}
	if err = f.rt.teamTasks.appendWithRetry(t.Context(), "still-proposed", in); !errors.Is(err, errTeamNotStarted) {
		t.Fatalf("append to a proposed team = %v, want errTeamNotStarted", err)
	}
}

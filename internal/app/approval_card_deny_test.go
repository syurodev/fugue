package app

import (
	"context"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
)

// stubCardHooks records that a team card hook was reached.
type stubCardHooks struct{}

func (stubCardHooks) validateTeamCardAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) applyTeamCardAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) validateTaskQuestionAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) applyTaskQuestionAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) validateTeamDeadlineAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) applyTeamDeadlineAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) validateTeamFinalReviewAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

func (stubCardHooks) applyTeamFinalReviewAnswer(context.Context, *interaction.Ticket, *interaction.Decision) error {
	return nil
}

// A relayed vendor tool that happens to carry a team tool name is not a team
// card: only a native ticket reaches the team card hooks.
func TestRelayedTicketNeverReachesTeamCardHooks(t *testing.T) {
	t.Parallel()
	svc := &InteractionService{
		teamCards: stubCardHooks{}, taskQuestions: stubCardHooks{},
		teamDeadlines: stubCardHooks{}, teamFinalReviews: stubCardHooks{},
	}
	for _, tool := range []string{teamProposeToolName, teamAmendToolName, taskAskToolName, teamDeadlineToolName, teamFinalReviewToolName} {
		native := &interaction.Ticket{Binding: interaction.Binding{ToolName: tool}}
		if _, _, ok := svc.resolveCardHooks(native); !ok {
			t.Fatalf("native %s must reach its hook", tool)
		}
		relayed := &interaction.Ticket{Relayed: true, Binding: interaction.Binding{ToolName: tool}}
		if _, _, ok := svc.resolveCardHooks(relayed); ok {
			t.Errorf("relayed %s was routed to a team hook", tool)
		}
	}
}

// The card's Deny, answered the way a client sends it, is a denial on every
// vendor, and its allow is an allow.
func TestApprovalCardDenyAndAllowTranslatePerVendor(t *testing.T) {
	t.Parallel()
	acp := []vendor.ServerRequestOption{
		{ID: "o1", Name: "Once", Kind: agy.PermissionOptionKindAllowOnce},
		{ID: "o2", Name: "No", Kind: agy.PermissionOptionKindRejectOnce},
	}
	cases := []struct {
		name    string
		method  string
		options []string
		details []vendor.ServerRequestOption
	}{
		{tVendorClaude, claudeCanUseToolMethod, []string{approveOptionAllow, CardActionAllowSession, "deny"}, []vendor.ServerRequestOption{
			{ID: approveOptionAllow, Name: tAllowLabel}, {ID: CardActionAllowSession, Name: "Allow for session", Kind: "hint"}, {ID: "deny", Name: tDenyLabel},
		}},
		{"codex command", tMethodCommand, []string{tAcceptKind, tAcceptSession, "decline", "cancel"}, nil},
		{"codex permissions", "item/permissions/requestApproval", []string{tTurn, tSession, "decline"}, nil},
		{tVendorAgy, agy.MethodSessionRequestPermission, []string{"o1", "o2"}, acp},
	}
	for _, tc := range cases {
		req := &vendor.ServerRequest{Method: tc.method, Kind: vendor.ServerRequestConfirm, Options: tc.options, OptionDetails: tc.details}
		allowed, denied := translateCardActions(t, tc.name, req)
		if allowed == 0 || denied == 0 {
			t.Errorf("%s: allowed=%d denied=%d", tc.name, allowed, denied)
		}
	}
}

// translateCardActions builds the card of a relayed request and counts how its
// actions translate: allowed and denied. Any mismatch is reported on t.
func translateCardActions(t *testing.T, name string, req *vendor.ServerRequest) (allowed, denied int) {
	t.Helper()
	spec, err := buildCodexRelaySpec("s", "t", "op", req)
	if err != nil {
		t.Fatal(err)
	}
	v := PendingInteractionView{Kind: tConfirm, OfferedOutcomes: []string{tAnswered, tDenied}}
	for _, o := range spec.Options {
		v.Options = append(v.Options, InteractionOption{ID: o.ID, Label: o.Label, Description: o.Description})
	}
	card := BuildApprovalCard(&v)
	for _, a := range card.Actions {
		ticket := &interaction.Ticket{Outcome: interaction.Outcome(a.Outcome), SelectedOptionID: a.OptionID}
		choice, ok := translateServerRelayedOutcome(ticket, req)
		if !ok {
			t.Fatalf("%s: action %s does not translate", name, a.ID)
		}
		wantAllow := a.ID != CardActionDeny && a.ID != CardActionDenyAlways && a.ID != CardActionCancel
		if choice.decision.Allow != wantAllow {
			t.Errorf("%s: %s gives Allow=%v", name, a.ID, choice.decision.Allow)
		}
		if wantAllow {
			allowed++
		} else {
			denied++
		}
	}
	return allowed, denied
}

// agy offers no bare denial: without a reject option the card has no deny.
func TestApprovalCardAgyWithoutRejectHasNoDeny(t *testing.T) {
	t.Parallel()
	v := relayedView(opt("o1", "Once", "allow_once"), opt("o2", "Always", "allow_always"))
	for _, a := range BuildApprovalCard(&v).Actions {
		if a.Outcome == tDenied {
			t.Fatalf("bare denied offered: %+v", a)
		}
	}
}

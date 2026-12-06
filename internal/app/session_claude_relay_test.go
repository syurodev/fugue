package app

// FUG-188: the Claude control-channel relay translation. The user's ticket
// maps onto the decision the adapter writes back as a control_response;
// outcomes without a verbatim answer (grants, cancellation, unavailability)
// stay untranslated so the caller resolves with the typed error instead of
// deciding for the user (VR-05).

import (
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/agy"
)

func TestIsClaudeControlMethod(t *testing.T) {
	t.Parallel()
	for _, method := range []string{controlMethodCanUseTool, "request_user_dialog"} {
		if !isClaudeControlMethod(method) {
			t.Fatalf("%q should be a Claude control method", method)
		}
	}
	for _, method := range []string{"", "item/commandExecution/requestApproval", agy.MethodSessionRequestPermission} {
		if isClaudeControlMethod(method) {
			t.Fatalf("%q should not be a Claude control method", method)
		}
	}
}

func TestTranslateClaudeRelayedOutcomeConfirms(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name    string
		ticket  interaction.Ticket
		want    vendor.Decision
		wantOK  bool
		wantOpt string
	}{
		{
			name:    "allow",
			ticket:  interaction.Ticket{Outcome: interaction.OutcomeAnswered, SelectedOptionID: claudeOptionAllow},
			want:    vendor.Decision{Allow: true},
			wantOK:  true,
			wantOpt: claudeOptionAllow,
		},
		{
			name:    "session grant",
			ticket:  interaction.Ticket{Outcome: interaction.OutcomeAnswered, SelectedOptionID: "allow_session"},
			want:    vendor.Decision{Allow: true, AllowSession: true},
			wantOK:  true,
			wantOpt: "allow_session",
		},
		{
			name:    "deny carries the user's note",
			ticket:  interaction.Ticket{Outcome: interaction.OutcomeAnswered, SelectedOptionID: claudeOptionDeny, Text: "use the sandbox instead"},
			want:    vendor.Decision{Allow: false, Message: "use the sandbox instead"},
			wantOK:  true,
			wantOpt: claudeOptionDeny,
		},
		{
			name:    "an unknown option id fails closed",
			ticket:  interaction.Ticket{Outcome: interaction.OutcomeAnswered, SelectedOptionID: "maybe"},
			want:    vendor.Decision{Allow: false},
			wantOK:  true,
			wantOpt: "maybe",
		},
	} {
		choice, ok := translateClaudeRelayedOutcome(&tc.ticket, vendor.ServerRequestConfirm)
		if ok != tc.wantOK {
			t.Fatalf("%s: ok = %v, want %v", tc.name, ok, tc.wantOK)
		}
		if !ok {
			continue
		}
		if diff := cmp.Diff(tc.want, choice.decision); diff != "" {
			t.Fatalf("%s: decision (-want +got):\n%s", tc.name, diff)
		}
		if choice.selectedOption != tc.wantOpt {
			t.Fatalf("%s: selected option = %q, want %q", tc.name, choice.selectedOption, tc.wantOpt)
		}
	}
}

// TestTranslateClaudeRelayedOutcomeHasNoVerbatimAnswer pins the outcomes the
// host never answers for the user: without a verbatim answer the relay
// resolves with the typed error instead (VR-05).
func TestTranslateClaudeRelayedOutcomeHasNoVerbatimAnswer(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name   string
		ticket interaction.Ticket
	}{
		{"answered confirm without a pick", interaction.Ticket{Outcome: interaction.OutcomeAnswered}},
		{"cancellation", interaction.Ticket{Outcome: interaction.OutcomeCancelled, TurnCancelled: true}},
		{"a session grant outcome", interaction.Ticket{Outcome: interaction.OutcomeAllowedSession}},
		{"unavailable", interaction.Ticket{Outcome: interaction.OutcomeUnavailable}},
		{"expired", interaction.Ticket{Outcome: interaction.OutcomeExpired}},
	} {
		if choice, ok := translateClaudeRelayedOutcome(&tc.ticket, vendor.ServerRequestConfirm); ok {
			t.Fatalf("%s: translated to %+v, want no verbatim answer", tc.name, choice.decision)
		}
	}
}

func TestTranslateClaudeRelayedOutcomeQuestions(t *testing.T) {
	t.Parallel()
	answered := interaction.Ticket{
		Outcome: interaction.OutcomeAnswered,
		Answers: []interaction.Answer{{QuestionID: "db", OptionIDs: []string{"Postgres"}}},
	}
	choice, ok := translateClaudeRelayedOutcome(&answered, vendor.ServerRequestQuestion)
	if !ok {
		t.Fatal("an answered question is translatable")
	}
	if diff := cmp.Diff(vendor.Decision{Allow: true, Answers: map[string][]string{"db": {"Postgres"}}}, choice.decision); diff != "" {
		t.Fatalf("question decision (-want +got):\n%s", diff)
	}
	denied := interaction.Ticket{Outcome: interaction.OutcomeDenied, Text: "closed"}
	choice, ok = translateClaudeRelayedOutcome(&denied, vendor.ServerRequestQuestion)
	if !ok || choice.decision.Allow {
		t.Fatalf("denied question = (%+v, %v), want a translatable deny", choice.decision, ok)
	}
}

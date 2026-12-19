package hostapi

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
)

const (
	fKindQ     = "question"
	fDenied    = "denied"
	fCancelled = "cancelled"
	fOne       = "One"
	fDenyLabel = "Deny"
)

func TestInteractionListPendingCarriesAnswerForm(t *testing.T) {
	t.Parallel()
	_, backend, sockPath := setupInteractionServer(t)
	backend.pendingMu.Lock()
	backend.pendingSeq++
	backend.pending["req-form"] = app.PendingInteractionView{
		RequestID: "req-form", Incarnation: backend.inc, SessionID: testSessionID, Kind: fKindQ,
		Summary: "Which?", Body: "plan\u200b", OfferedOutcomes: []string{cardAnswered, fCancelled},
		Questions: []app.InteractionQuestion{{
			QuestionID: "a", Prompt: "Which?", Header: "H\u05d0", AllowText: true, MultiSelect: true,
			Options: []app.InteractionOption{{ID: "o1", Label: fOne, Description: "d"}},
		}},
	}
	// The shape a relayed secret question has in production: answered or
	// denied, the question text as summary, the session's workspace, no body.
	backend.pending["req-secret"] = app.PendingInteractionView{
		RequestID: "req-secret", Incarnation: backend.inc, SessionID: testSessionID, Kind: fKindQ,
		Summary: "Token?", OfferedOutcomes: []string{cardAnswered, fDenied}, WorkspaceID: "ws-9",
		Questions: []app.InteractionQuestion{{QuestionID: "b", Prompt: "Token?", Secret: true, AllowText: true}},
	}
	backend.pending["req-sel"] = app.PendingInteractionView{
		RequestID: "req-sel", Incarnation: backend.inc, SessionID: testSessionID, Kind: "select",
		Summary: "pick", OfferedOutcomes: []string{"allowed_once", fDenied},
		Options: []app.InteractionOption{{ID: "o1", Label: fOne}},
	}
	backend.pendingMu.Unlock()

	interClient, hostClient, httpClient := newInteractionClient(t, sockPath)
	t.Cleanup(httpClient.CloseIdleConnections)
	if _, err := hostClient.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	list, err := interClient.ListPending(t.Context(), connect.NewRequest(&interactionv1.ListPendingRequest{}))
	if err != nil {
		t.Fatal(err)
	}
	byID := map[string]*interactionv1.ApprovalCard{}
	for _, r := range list.Msg.Requests {
		byID[r.RequestId] = r.GetCard()
	}
	assertQuestionFormCard(t, byID["req-form"])
	assertSecretQuestionCard(t, byID["req-secret"])
	sel := byID["req-sel"]
	if sel.GetKind() != "select" || sel.GetHeading() != "Selection required" || len(sel.GetActions()) != 2 {
		t.Fatalf("select card: %+v", sel)
	}
	if a := sel.GetActions()[0]; a.GetOutcome() != "allowed_once" || a.GetOptionId() != "o1" || a.GetId() != "select_1" {
		t.Fatalf("select action: %+v", a)
	}
}

func assertQuestionFormCard(t *testing.T, c *interactionv1.ApprovalCard) {
	t.Helper()
	if c.GetKind() != fKindQ || c.GetHeading() != "Agent question" || c.GetBody() != `plan\u{200B}` || !c.GetHasHiddenCharacters() || !c.GetHasRtlCharacters() {
		t.Fatalf("question card: %+v", c)
	}
	assertCancelSubmit(t, c)
	if len(c.GetQuestions()) != 1 {
		t.Fatalf("questions: %+v", c.GetQuestions())
	}
	assertTextQuestion(t, c.GetQuestions()[0])
}

func assertTextQuestion(t *testing.T, a *interactionv1.QuestionForm) {
	t.Helper()
	if a.GetHeader() != `H\u{5D0}` || !a.GetMultiSelect() || !a.GetAcceptsText() || a.GetRequirement() != "options_or_text" ||
		a.GetMaxTextBytes() != app.MaxInteractionAnswerBytes || a.GetOptions()[0].GetId() != "o1" || a.GetOptions()[0].GetDescription() != "d" {
		t.Fatalf("question a: %+v", a)
	}
}

func assertSecretQuestionCard(t *testing.T, c *interactionv1.ApprovalCard) {
	t.Helper()
	if ca := c.GetCancelAction(); ca.GetLabel() != fDenyLabel || ca.GetOutcome() != fDenied {
		t.Fatalf("relayed question cancel: %+v", ca)
	}
	if len(c.GetQuestions()) != 1 {
		t.Fatalf("questions: %+v", c.GetQuestions())
	}
	b := c.GetQuestions()[0]
	if !b.GetSecret() || b.GetAcceptsText() || b.GetMaxTextBytes() != app.MaxInteractionSecretBytes || b.GetRequirement() != "secret" ||
		b.GetSecretForm().GetWorkspaceId() != "ws-9" || b.GetSecretForm().GetSaveLabel() == "" {
		t.Fatalf("secret question: %+v", b)
	}
}

func assertCancelSubmit(t *testing.T, c *interactionv1.ApprovalCard) {
	t.Helper()
	if ca := c.GetCancelAction(); ca.GetLabel() != "Cancel" || ca.GetOutcome() != fCancelled || ca.OptionId != nil || c.GetSubmitLabel() != "Submit answer" {
		t.Fatalf("cancel/submit: %+v", c)
	}
}

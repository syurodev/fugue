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
		Summary: "q", Body: "plan\u200b", OfferedOutcomes: []string{cardAnswered, fDenied}, WorkspaceID: "ws-9",
		Questions: []app.InteractionQuestion{
			{
				QuestionID: "a", Prompt: "Which?", Header: "H\u05d0", AllowText: true, MultiSelect: true,
				Options: []app.InteractionOption{{ID: "o1", Label: fOne, Description: "d"}},
			},
			{QuestionID: "b", Prompt: "Token?", Secret: true, AllowText: true},
		},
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
	if ca := c.GetCancelAction(); ca.GetLabel() != fDenyLabel || ca.GetOutcome() != fDenied || ca.OptionId != nil || c.GetSubmitLabel() != "Submit answer" {
		t.Fatalf("cancel/submit: %+v", c)
	}
	assertQuestionFormRules(t, c.GetQuestions())
}

func assertQuestionFormRules(t *testing.T, qs []*interactionv1.QuestionForm) {
	t.Helper()
	if len(qs) != 2 {
		t.Fatalf("questions: %+v", qs)
	}
	assertTextQuestion(t, qs[0])
	assertSecretQuestion(t, qs[1])
}

func assertTextQuestion(t *testing.T, a *interactionv1.QuestionForm) {
	t.Helper()
	if a.GetHeader() != `H\u{5D0}` || !a.GetMultiSelect() || !a.GetAcceptsText() || a.GetRequirement() != "options_or_text" ||
		a.GetMaxTextBytes() != 16<<10 || a.GetOptions()[0].GetId() != "o1" || a.GetOptions()[0].GetDescription() != "d" {
		t.Fatalf("question a: %+v", a)
	}
}

func assertSecretQuestion(t *testing.T, b *interactionv1.QuestionForm) {
	t.Helper()
	if !b.GetSecret() || b.GetAcceptsText() || b.GetMaxTextBytes() != 64<<10 || b.GetRequirement() != "secret" ||
		b.GetSecretForm().GetWorkspaceId() != "ws-9" || b.GetSecretForm().GetSaveLabel() == "" {
		t.Fatalf("question b: %+v", b)
	}
}

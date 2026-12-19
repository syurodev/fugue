package hostapi

import (
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	interactionv1 "github.com/syurodev/fugue/pkg/pb/fugue/interaction/v1"
)

const (
	cardHigh     = "high"
	cardAnswered = "answered"
	cardAllow    = "allow"
	cardProd     = "prod"
)

func TestInteractionListPendingCarriesApprovalCard(t *testing.T) {
	t.Parallel()
	_, backend, sockPath := setupInteractionServer(t)
	backend.pendingMu.Lock()
	backend.pendingSeq++
	backend.pending["req-card"] = app.PendingInteractionView{
		RequestID: "req-card", Incarnation: backend.inc, SessionID: testSessionID,
		Tool: "Bash", Kind: testKindConfirm, Risk: "destructive", EnvTag: cardProd,
		Summary:         "run it",
		Detail:          "{\"command\":\"ls \u202e\",\"timeout\":5}",
		WorkerID:        "0198a1b2-c3d4-7e5f-8a6b-0123456789ab",
		OfferedOutcomes: []string{cardAnswered, "denied"},
		Options:         []app.InteractionOption{{ID: cardAllow, Label: "Allow"}},
	}
	backend.pending["req-q"] = app.PendingInteractionView{
		RequestID: "req-q", Incarnation: backend.inc, SessionID: testSessionID,
		Kind: "question", Summary: "Which one?", OfferedOutcomes: []string{cardAnswered, "cancelled"},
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
	byID := map[string]*interactionv1.PendingRequest{}
	for _, r := range list.Msg.Requests {
		byID[r.RequestId] = r
	}
	assertConfirmCard(t, byID["req-card"])
	q := byID["req-q"].GetCard()
	if len(q.Actions) != 0 || q.GetPrompt() != "Asked you: Which one?" {
		t.Fatalf("question card: %+v", q)
	}
}

func assertConfirmCard(t *testing.T, req *interactionv1.PendingRequest) {
	t.Helper()
	card := req.GetCard()
	if card.GetTitle() != "Bash" || card.GetRisk().GetLevel() != cardHigh || !card.GetRisk().GetCareful() || card.GetRisk().GetLabel() != "High risk · Production" {
		t.Fatalf("card header: %+v", card)
	}
	acts := card.GetActions()
	if len(acts) != 2 || acts[0].GetId() != "allow_once" || acts[0].GetOutcome() != cardAnswered ||
		acts[0].GetOptionId() != cardAllow || acts[0].GetEmphasis() != "secondary" || acts[1].GetEmphasis() != "danger" {
		t.Fatalf("card actions: %+v", acts)
	}
	assertConfirmPreview(t, req)
}

func assertConfirmPreview(t *testing.T, req *interactionv1.PendingRequest) {
	t.Helper()
	card := req.GetCard()
	pv := card.GetPreview()
	if pv.GetText() != `ls \u{202E}` || pv.GetLanguage() != "sh" || pv.GetHiddenFieldCount() != 1 || !pv.GetHasHiddenCharacters() ||
		!strings.Contains(pv.GetFullInput(), `\u{202E}`) {
		t.Fatalf("card preview: %+v", pv)
	}
	if card.GetWorkerLabel() != "agy worker 0198a1b2" {
		t.Fatalf("worker label %q", card.GetWorkerLabel())
	}
	if !strings.Contains(req.GetDetail(), "\u202e") {
		t.Fatal("raw detail must stay raw")
	}
}

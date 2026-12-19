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
	cardTool     = "Bash"
	cardDeny     = "deny"
)

func TestInteractionListPendingCarriesApprovalCard(t *testing.T) {
	t.Parallel()
	_, backend, sockPath := setupInteractionServer(t)
	backend.pendingMu.Lock()
	backend.pendingSeq++
	backend.pending["req-card"] = app.PendingInteractionView{
		RequestID: "req-card", Incarnation: backend.inc, SessionID: testSessionID,
		Tool: cardTool, Kind: testKindConfirm, Risk: "destructive", EnvTag: cardProd,
		Summary:         "run it",
		Detail:          "{\"command\":\"ls \u202e\",\"timeout\":5}",
		WorkerID:        "0198a1b2-c3d4-7e5f-8a6b-0123456789ab",
		OfferedOutcomes: []string{cardAnswered, "denied"},
		Options:         []app.InteractionOption{{ID: cardAllow, Label: "Allow"}, {ID: cardDeny, Label: "Deny"}},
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
	if risk := card.GetRisk(); risk.GetLevel() != cardHigh || !risk.GetCareful() || risk.GetLabel() != "High risk · Production" || risk.GetTone() != "danger" {
		t.Fatalf("card risk: %+v", risk)
	}
	if card.GetTitle() != cardTool {
		t.Fatalf("card title: %q", card.GetTitle())
	}
	assertConfirmActions(t, card.GetActions())
	assertConfirmPreview(t, req)
}

func assertConfirmActions(t *testing.T, acts []*interactionv1.CardAction) {
	t.Helper()
	if len(acts) != 2 {
		t.Fatalf("card actions: %+v", acts)
	}
	if acts[0].GetId() != "allow_once" || acts[0].GetOutcome() != cardAnswered || acts[0].GetOptionId() != cardAllow || acts[0].GetEmphasis() != "secondary" {
		t.Fatalf("allow action: %+v", acts[0])
	}
	if acts[1].GetEmphasis() != "danger" || acts[1].GetOptionId() != cardDeny {
		t.Fatalf("deny action: %+v", acts[1])
	}
}

func assertConfirmPreview(t *testing.T, req *interactionv1.PendingRequest) {
	t.Helper()
	card := req.GetCard()
	pv := card.GetPreview()
	if pv.GetText() != `ls \u{202E}` || pv.GetLanguage() != "sh" || pv.GetHiddenFieldCount() != 1 || !pv.GetHasHiddenCharacters() || pv.GetHasRtlCharacters() ||
		!strings.Contains(pv.GetFullInput(), `\u{202E}`) || pv.GetFullInputIsDetail() || pv.GetTextTruncated() {
		t.Fatalf("card preview: %+v", pv)
	}
	if card.GetSummary() != "run it" || card.GetWorkerLabel() != "agy worker 0198a1b2" {
		t.Fatalf("summary %q worker label %q", card.GetSummary(), card.GetWorkerLabel())
	}
	if !strings.Contains(req.GetDetail(), "\u202e") {
		t.Fatal("raw detail must stay raw")
	}
}

// A response past the budget still lists every request; the later ones lose
// their full input and say so.
func TestInteractionListPendingCardBudget(t *testing.T) {
	t.Parallel()
	_, backend, sockPath := setupInteractionServer(t)
	detail := `{"command":"ls","x":"` + strings.Repeat("a", 200<<10) + "\u202e" + `"}`
	backend.pendingMu.Lock()
	for i := range 64 {
		id := "req-" + string(rune('A'+i/26)) + string(rune('a'+i%26))
		backend.pendingSeq++
		backend.pending[id] = app.PendingInteractionView{
			RequestID: id, Incarnation: backend.inc, SessionID: testSessionID, Tool: cardTool, Kind: testKindConfirm,
			Detail: detail, OfferedOutcomes: []string{"denied"},
		}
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
	kept, omitted := countCardBudget(t, list.Msg.Requests)
	if len(list.Msg.Requests) != 64 || omitted == 0 || kept == 0 {
		t.Fatalf("listed=%d kept=%d omitted=%d", len(list.Msg.Requests), kept, omitted)
	}
}

func countCardBudget(t *testing.T, reqs []*interactionv1.PendingRequest) (kept, omitted int) {
	t.Helper()
	for _, r := range reqs {
		pv := r.GetCard().GetPreview()
		switch {
		case pv.GetFullInputOmitted() && pv.GetFullInput() == "" && pv.GetHasHiddenCharacters():
			omitted++
		case pv.GetFullInput() != "":
			kept++
		default:
			t.Fatalf("request %s: neither carried nor omitted: %+v", r.RequestId, pv)
		}
	}
	return kept, omitted
}

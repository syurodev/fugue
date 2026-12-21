package app

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	extrasSession = "agy-session"
	extrasTurn    = "extras-turn"
	extrasWorker  = "3f2a9c1b-7d4e-4b8a-9c11-0123456789ab"
	extrasStep    = "secret plan step"
	extrasNotice  = "secret notice text"
)

// recordExtrasSession stores an agy session with a plan, a notice, a multi-agent prompt, a lead message and a
// tool call raised by a worker.
func recordExtrasSession(t *testing.T, f *transcriptFixture) {
	t.Helper()
	if err := f.store.CreateSession(t.Context(), &vendorstore.Session{
		ID: extrasSession, Vendor: VendorAGY, AccountID: "a", Role: "r", State: vendorstore.StateStarting,
	}); err != nil {
		t.Fatal(err)
	}
	if err := f.service.RegisterSession(extrasSession); err != nil {
		t.Fatal(err)
	}
	items := []transcript.Item{
		{ID: "x-lead", Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: string(SessionNodeLead)}, Content: transcript.UserMessageContent{Text: "status please"}},
		{ID: "x-swarm", Kind: transcript.UserMessage, Metadata: transcript.UserMessageMetadata{Origin: decidedByUser}, Content: transcript.UserMessageContent{Text: "/swarm do the thing"}},
		{ID: "x-plan", Kind: transcript.Plan, Metadata: transcript.PlanMetadata{Steps: 2, Current: 2}, Content: transcript.PlanContent{Steps: []string{"first", extrasStep}}},
		{ID: "x-tool", Kind: transcript.ToolCall, Metadata: transcript.ToolCallMetadata{ToolName: rowsTool, Status: rowsSucceeded, WorkerID: extrasWorker}, Content: transcript.ToolCallContent{Title: "ls", Input: rowsCommand, Output: "ok"}},
		{ID: "x-notice", Kind: transcript.Notice, Metadata: transcript.NoticeMetadata{Level: "warning", Code: "unsupported_event"}, Content: transcript.NoticeContent{Text: extrasNotice + " ×3"}},
	}
	events := make([]*vendorstore.Event, 0, len(items)+1)
	events = append(events, &vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: extrasTurn, State: vendorstore.StateRunning})
	for i := range items {
		item := &items[i]
		content, err := json.Marshal(item.Content)
		if err != nil {
			t.Fatal(err)
		}
		events = append(events, &vendorstore.Event{
			Type: vendorstore.TranscriptItemRecorded,
			Item: &vendorstore.Item{ID: item.ID, TurnID: extrasTurn, Kind: string(item.Kind), Metadata: storeMetadata(item.Metadata), Content: content},
		})
	}
	if _, err := f.store.AppendBatch(t.Context(), extrasSession, 1, events); err != nil {
		t.Fatal(err)
	}
}

func chipKinds(spec *transcript.RowSpec) []string {
	kinds := make([]string, len(spec.Chips))
	for i := range spec.Chips {
		kinds[i] = spec.Chips[i].Kind
	}
	return kinds
}

func readExtras(t *testing.T, f *transcriptFixture) TranscriptRowsResult {
	t.Helper()
	result, err := f.service.TranscriptRows(t.Context(), TranscriptRowsParams{Session: extrasSession})
	if err != nil {
		t.Fatal(err)
	}
	return result
}

func TestRowsCarryPlanNoticeOriginAndChips(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordExtrasSession(t, f)
	open := readExtras(t, f)
	plan := rowItem(t, &open, "x-plan").Spec.Detail.Plan
	if plan == nil || len(plan.Steps) != 2 || plan.Steps[0].State != transcript.StepCompleted ||
		plan.Steps[1].Text != extrasStep || plan.Steps[1].State != transcript.StepInProgress {
		t.Fatalf("plan = %+v", plan)
	}
	notice := rowItem(t, &open, "x-notice").Spec.Detail.Notice
	if notice == nil || notice.Level != transcript.NoticeWarning || notice.Count != 3 || !strings.Contains(notice.Text, extrasNotice) {
		t.Fatalf("notice = %+v", notice)
	}
}

func TestRowsCarryOriginAndChips(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordExtrasSession(t, f)
	open := readExtras(t, f)
	if got := rowItem(t, &open, "x-lead").Spec.OriginLabel; got != "From lead" {
		t.Errorf("origin label = %q", got)
	}
	if kinds := chipKinds(&rowItem(t, &open, "x-swarm").Spec); len(kinds) != 1 || kinds[0] != transcript.ChipQuotaHeavy {
		t.Errorf("swarm prompt chips = %v", kinds)
	}
	if kinds := chipKinds(&rowItem(t, &open, "x-tool").Spec); len(kinds) != 1 || kinds[0] != transcript.ChipWorker {
		t.Errorf("worker tool chips = %v", kinds)
	}
}

func TestLockedRowsCarryNoPlanStepNoticeTextOrQuotaChip(t *testing.T) {
	t.Parallel()
	f := newTranscriptFixture(t, nil)
	recordExtrasSession(t, f)
	readExtras(t, f) // warm the view cache: a lock must still hide it
	f.vault.Lock()
	locked := readExtras(t, f)
	if plan := rowItem(t, &locked, "x-plan").Spec.Detail.Plan; plan == nil || len(plan.Steps) != 0 || !plan.Locked {
		t.Errorf("a locked plan = %+v", plan)
	}
	if notice := rowItem(t, &locked, "x-notice").Spec.Detail.Notice; notice == nil || notice.Text != "" || notice.Count != 0 || !notice.Locked {
		t.Errorf("a locked notice = %+v", notice)
	}
	if kinds := chipKinds(&rowItem(t, &locked, "x-swarm").Spec); len(kinds) != 0 {
		t.Errorf("a locked prompt has no quota chip: %v", kinds)
	}
}

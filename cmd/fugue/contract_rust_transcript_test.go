package main

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/vendorstore"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
)

// TranscriptService: refusals, and every read of a stored transcript while the
// vault is locked, where neither host may show any protected text. What an
// unlocked read shows depends on the redactor, which the tests of
// core/crates/hostd pin until the two hosts hold the same secrets.

const (
	transcriptDone = "done"
	transcriptNone = "nobody"
	// transcriptTask ties the nested change to its subagent.
	transcriptTask = "task-7"
)

func transcriptCases() []contractCase {
	return []contractCase{
		{name: "transcript refusals", seed: seedKeyring, run: runTranscriptRefusals},
		{name: "a locked transcript shows metadata only", seed: seedTranscript, seededTables: true, run: runTranscriptLocked},
	}
}

// seedTranscript stores one closed session, which no host recovers or resumes.
func seedTranscript(t *testing.T, dataDir string) {
	t.Helper()
	seedKeyring(t, dataDir)
	exit := 0
	const recorded = vendorstore.TranscriptItemRecorded
	results := runGo(t, dataDir, []vendorOp{
		createOp(&vendorstore.Session{
			ID: transcriptDone, Vendor: app.VendorClaude, AccountID: parityAccount, Role: parityRole, State: vendorstore.StateStarting,
		}),
		appendOp(transcriptDone, 1,
			&vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: "t1", State: vendorstore.StateRunning},
			vendorItem(recorded, "ask", vendorstore.KindUserMessage, 0, &vendorstore.ItemMetadata{}, "ask"),
			vendorItem(recorded, "think", vendorstore.KindReasoning, 0, &vendorstore.ItemMetadata{}, "think"),
			vendorItem(recorded, "call", vendorstore.KindToolCall, 0, &vendorstore.ItemMetadata{
				Tool: "Bash", Status: vendorstore.ToolSucceeded, ExitCode: &exit, DurationMillis: 1200,
			}, "call"),
			vendorItem(recorded, "run", vendorstore.KindSubagent, 0, &vendorstore.ItemMetadata{
				Status: vendorstore.ToolSucceeded, TaskID: transcriptTask, StepCount: 1, DurationMillis: 3000,
			}, "run"),
			vendorItem(recorded, "child", vendorstore.KindFileChange, 0, &vendorstore.ItemMetadata{
				TaskID: transcriptTask, ChangeKind: "modify", LinesAdded: 2, LinesRemoved: 1,
			}, "child"),
			vendorItem(recorded, "say", vendorstore.KindAssistantMessage, 0, &vendorstore.ItemMetadata{Model: "claude-sonnet-4-6"}, "say"),
			&vendorstore.Event{Type: vendorstore.VendorTurnEnded, TurnID: "t1", Outcome: vendorstore.OutcomeCompleted},
		),
		appendOp(transcriptDone, 9, &vendorstore.Event{
			Type: vendorstore.VendorSessionClosed, StopProof: vendorstore.StopProved,
		}),
	})
	for i, result := range results {
		if !strings.HasPrefix(result, "result ok ") {
			t.Fatalf("seed operation %d: %s", i, result)
		}
	}
}

func (h *contractHost) transcriptClient() (*contractConn, transcriptv1connect.TranscriptServiceClient) {
	h.t.Helper()
	conn := h.join(hostv1.ClientKind_CLIENT_KIND_APP)
	return conn, transcriptv1connect.NewTranscriptServiceClient(conn.hc, probeBaseURL)
}

func runTranscriptRefusals(h *contractHost) {
	unhelloed := transcriptv1connect.NewTranscriptServiceClient(h.connect().hc, probeBaseURL)
	contractCall(h, "page before hello", unhelloed.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: transcriptNone})
	conn, client := h.transcriptClient()
	contractCall(h, "page", client.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: transcriptNone})
	contractCall(h, "negative page", client.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: transcriptNone, BeforeSequence: -1})
	contractCall(h, "item", client.TranscriptItem, &transcriptv1.TranscriptItemRequest{SessionId: transcriptNone, ItemId: transcriptNone})
	contractCall(h, "rows", client.TranscriptRows, &transcriptv1.TranscriptRowsRequest{SessionId: transcriptNone})
	contractCall(h, "negative rows", client.TranscriptRows, &transcriptv1.TranscriptRowsRequest{SessionId: transcriptNone, BeforeSequence: -1})
	contractCall(h, "subagents", client.TranscriptSubagents, &transcriptv1.TranscriptSubagentsRequest{SessionId: transcriptNone})
	contractCall(h, "subagent rows", client.TranscriptSubagentRows,
		&transcriptv1.TranscriptSubagentRowsRequest{SessionId: transcriptNone, SubagentItemId: transcriptNone})
	contractCall(h, "detail", client.TranscriptItemDetail, &transcriptv1.TranscriptItemDetailRequest{SessionId: transcriptNone, ItemId: transcriptNone})
	contractCall(h, "image of nothing", client.ReadRemoteImage, &transcriptv1.ReadRemoteImageRequest{})
	contractCall(h, "image", client.ReadRemoteImage,
		&transcriptv1.ReadRemoteImageRequest{SessionId: transcriptNone, Src: "https://example.com/a.png"})
	for _, topic := range []string{"transcript:" + transcriptNone, "transcript-delta:" + transcriptNone} {
		events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: topic})
		h.record(topic, events.next())
	}
}

func runTranscriptLocked(h *contractHost) {
	conn, client := h.transcriptClient()
	for _, topic := range []string{"transcript:" + transcriptDone, "transcript-delta:" + transcriptDone} {
		events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: topic})
		h.record(topic, events.next())
	}
	contractCall(h, "page", client.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: transcriptDone})
	contractCall(h, "short page", client.TranscriptPage,
		&transcriptv1.TranscriptPageRequest{SessionId: transcriptDone, BeforeSequence: 6, Limit: 2})
	contractCall(h, "item", client.TranscriptItem, &transcriptv1.TranscriptItemRequest{SessionId: transcriptDone, ItemId: "say"})
	contractCall(h, "missing item", client.TranscriptItem,
		&transcriptv1.TranscriptItemRequest{SessionId: transcriptDone, ItemId: transcriptNone})
	for _, rows := range []struct {
		step    string
		request *transcriptv1.TranscriptRowsRequest
	}{
		{"rows", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone}},
		{"last rows", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone, Limit: 2}},
		{"rows before", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone, BeforeSequence: 6, Limit: 1}},
		{"rows from", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone, FromSequence: 4}},
		{"rows of a turn", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone, TurnOfSequence: 4}},
		{"rows of no item", &transcriptv1.TranscriptRowsRequest{SessionId: transcriptDone, TurnOfSequence: 99}},
	} {
		contractCall(h, rows.step, client.TranscriptRows, rows.request)
	}
	contractCall(h, "subagents", client.TranscriptSubagents, &transcriptv1.TranscriptSubagentsRequest{SessionId: transcriptDone})
	contractCall(h, "subagent rows", client.TranscriptSubagentRows,
		&transcriptv1.TranscriptSubagentRowsRequest{SessionId: transcriptDone, SubagentItemId: "run"})
	contractCall(h, "missing run", client.TranscriptSubagentRows,
		&transcriptv1.TranscriptSubagentRowsRequest{SessionId: transcriptDone, SubagentItemId: "call"})
	contractCall(h, "detail", client.TranscriptItemDetail,
		&transcriptv1.TranscriptItemDetailRequest{SessionId: transcriptDone, ItemId: "call"})
	contractCall(h, "image", client.ReadRemoteImage,
		&transcriptv1.ReadRemoteImageRequest{SessionId: transcriptDone, Src: "https://example.com/a.png"})
}

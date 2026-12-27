package main

import (
	"slices"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// An answer fugue-hostd stores as cut off (docs/ports.md) is an ordinary
// message of the Go host: it keeps the stored status and marks nothing.

const (
	contractCutShort = "contract cut short"
	cutShortText     = "an answer cut short"
	cutOffLabel      = "Cut off"
)

// cutShort starts an answer that never ends, when line asks for one: its text
// streams, and a tool call after it says that both hosts have read the text.
func cutShort(line string, holding *bool) bool {
	if !strings.Contains(line, contractCutShort) {
		return false
	}
	const stream = `{"type":"stream_event","api_message_id":"msg-cut","event":`
	emitFailureUXLine(stream + `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}`)
	emitFailureUXLine(stream + `{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"` + cutShortText + `"}}}`)
	emitFailureUXLine(`{"type":"assistant","uuid":"u-cut","message":{"id":"msg-tool","role":"assistant",` +
		`"content":[{"type":"tool_use","id":"toolu_cut","name":"Read","input":{}}]}}`)
	*holding = true
	return true
}

// The Go host reads an answer fugue-hostd stored when its session closed.
func TestRustContractGoReadsCutOffAnswers(t *testing.T) {
	t.Parallel()
	s, id := storeCutShort(t)

	back := spawnHost(t, probeGoHost, s)
	unlockedVendors(t, back, s)
	transcripts := servedTranscripts(t, back, s)
	said := answerEntries(t, transcripts, id)
	if len(said) != 1 || said[0].GetKind() != transcriptv1.TranscriptKind_TRANSCRIPT_KIND_ASSISTANT_MESSAGE ||
		said[0].GetView().GetText() != cutShortText {
		t.Errorf("the Go host reads the answers %v, want one message %q", said, cutShortText)
	}
	rows, err := transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: id}))
	if err != nil || len(rows.Msg.GetRows()) == 0 {
		t.Errorf("rows of the Go host: %v", err)
	}
	if marks := chipLabels(rows.Msg); slices.Contains(marks, cutOffLabel) {
		t.Errorf("the Go host marks %q", marks)
	}
}

// storeCutShort has fugue-hostd close a session while its answer streams, and
// stops the host.
func storeCutShort(t *testing.T) (scratch, string) {
	t.Helper()
	p, s, vendors := vendorHost(t, flagControls)
	started, err := vendors.StartSession(t.Context(), connect.NewRequest(
		startOf("start-1", vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
	if err != nil {
		t.Fatalf("start: %v", err)
	}
	id := started.Msg.GetSession().GetSessionId()
	send := &vendorsv1.SendRequest{CommandId: "send-cut", SessionId: id, Text: contractCutShort}
	if _, err = vendors.Send(t.Context(), connect.NewRequest(send)); err != nil {
		t.Fatalf("send: %v", err)
	}
	transcripts := servedTranscripts(t, p, s)
	testutil.Poll(t, "the tool call after the streamed text", func() bool {
		return slices.ContainsFunc(pageEntries(t, transcripts, id), func(entry *transcriptv1.TranscriptEntry) bool {
			return entry.GetKind() == transcriptv1.TranscriptKind_TRANSCRIPT_KIND_TOOL_CALL
		})
	})
	closing := &vendorsv1.CloseSessionRequest{CommandId: "close-cut", SessionId: id}
	if _, err = vendors.CloseSession(t.Context(), connect.NewRequest(closing)); err != nil {
		t.Fatalf("close: %v", err)
	}
	said := answerEntries(t, transcripts, id)
	if len(said) != 1 || said[0].GetView().GetText() != cutShortText {
		t.Fatalf("fugue-hostd holds the answers %v, want one %q", said, cutShortText)
	}
	rows, err := transcripts.TranscriptRows(t.Context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: id}))
	if err != nil {
		t.Fatalf("rows: %v", err)
	}
	if marks := chipLabels(rows.Msg); !slices.Equal(marks, []string{cutOffLabel}) {
		t.Errorf("fugue-hostd marks %q, want %q once", marks, cutOffLabel)
	}
	if err = p.cmd.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatalf("signal: %v", err)
	}
	if code := exitCodeOf(t, p); code != exitOK {
		t.Fatalf("fugue-hostd exited %d: %s", code, p.stderr.String())
	}
	return s, id
}

// chipLabels are the marks of the rows' items.
func chipLabels(rows *transcriptv1.TranscriptRowsResponse) []string {
	var labels []string
	for _, item := range rows.GetItems() {
		for _, chip := range item.GetSpec().GetChips() {
			labels = append(labels, chip.GetLabel())
		}
	}
	return labels
}

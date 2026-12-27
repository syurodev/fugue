package main

import (
	"os"
	"slices"
	"strings"
	"syscall"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendorstore"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1/vendorsv1connect"
)

// An answer fugue-hostd stores as cut off (docs/ports.md) is an ordinary
// message of the Go host: it keeps the stored status and marks nothing.

const (
	contractCutShort = "contract cut short"
	cutShortText     = "an answer cut short"
	cutOffLabel      = "Cut off"
	contractAlone    = "contract alone "
	aloneText        = "said without being asked"
	// What becomes of the block the CLI started by itself.
	aloneWhole = "whole"
	aloneOpen  = "open"
	aloneGone  = "gone"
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

// speakAlone ends the turn of the prompt and then has the CLI say something by
// itself, as after a background task: a whole answer, one left open, or one left
// open by a CLI that then exits.
func speakAlone(line string, holding *bool) bool {
	_, rest, found := strings.Cut(line, contractAlone)
	if !found {
		return false
	}
	how, _, _ := strings.Cut(rest, `"`)
	const result = `{"type":"result","subtype":"success","is_error":false,"result":"done","stop_reason":"end_turn",` +
		`"num_turns":1,"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}`
	message := "msg_alone_" + how
	stream := func(uuid, event string) {
		emitFailureUXLine(`{"type":"stream_event","uuid":"` + uuid + `","api_message_id":"` + message + `","event":` + event + `}`)
	}
	emitFailureUXLine(result)
	stream("0b0e3c1a-1111-4111-8111-000000000001", `{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}`)
	stream("0b0e3c1a-1111-4111-8111-000000000002",
		`{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"`+aloneText+`"}}`)
	switch how {
	case aloneWhole:
		emitFailureUXLine(`{"type":"assistant","uuid":"0b0e3c1a-1111-4111-8111-000000000003","message":{"id":"` + message +
			`","role":"assistant","content":[{"type":"text","text":"` + aloneText + `"}]}}`)
		stream("0b0e3c1a-1111-4111-8111-000000000004", `{"type":"content_block_stop","index":0}`)
		emitFailureUXLine(result)
	case aloneOpen:
		// The host has read the text once it shows the mode reported after it.
		emitFailureUXLine(`{"type":"system","subtype":"status","permissionMode":"plan",` +
			`"session_id":"3f2504e0-4f89-41d3-9a0c-0305e82c3301"}`)
		*holding = true
	default:
		os.Exit(3)
	}
	return true
}

// What the CLI says by itself is stored once, in a vendor turn of its own that
// the store takes, opened and ended once: whole while the session runs, and cut
// off at a close and at an exit of the CLI.
func TestRustContractKeepsWhatTheCLISaysByItself(t *testing.T) {
	t.Parallel()
	p, s, vendors := vendorHost(t, flagControls)
	transcripts := servedTranscripts(t, p, s)
	turns := map[string]string{}
	for how, status := range map[string]string{aloneWhole: "", aloneOpen: "cut_off", aloneGone: "cut_off"} {
		id := promptAlone(t, vendors, how)
		settleAlone(t, vendors, transcripts, id, how)
		said := answerEntries(t, transcripts, id)
		if len(said) != 1 || said[0].GetView().GetText() != aloneText || said[0].GetMetadata().GetStatus() != status ||
			said[0].GetTurnOrigin() != "vendor" {
			t.Fatalf("%s: the answers are %v, want one %q of a vendor turn with status %q", how, said, aloneText, status)
		}
		turns[id] = said[0].GetTurnId()
	}
	if err := p.cmd.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatalf("signal: %v", err)
	}
	if code := exitCodeOf(t, p); code != exitOK {
		t.Fatalf("fugue-hostd exited %d: %s", code, p.stderr.String())
	}
	requireTurnsOpenedAndEnded(t, s.dataDir, turns)
}

// promptAlone starts a session and sends the prompt after which the CLI speaks
// by itself.
func promptAlone(t *testing.T, vendors vendorsv1connect.VendorServiceClient, how string) string {
	t.Helper()
	started, err := vendors.StartSession(t.Context(), connect.NewRequest(
		startOf("start-"+how, vendorsv1.Vendor_VENDOR_CLAUDE, contractWorkspace)))
	if err != nil {
		t.Fatalf("%s: start: %v", how, err)
	}
	id := started.Msg.GetSession().GetSessionId()
	send := &vendorsv1.SendRequest{CommandId: "send-" + how, SessionId: id, Text: contractAlone + how}
	if _, err = vendors.Send(t.Context(), connect.NewRequest(send)); err != nil {
		t.Fatalf("%s: send: %v", how, err)
	}
	return id
}

// settleAlone brings the session to where its block is stored.
func settleAlone(
	t *testing.T, vendors vendorsv1connect.VendorServiceClient,
	transcripts transcriptv1connect.TranscriptServiceClient, id, how string,
) {
	t.Helper()
	listed := func(is func(*vendorsv1.VendorSession) bool) func() bool {
		return func() bool {
			res, err := vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
			return err == nil && slices.ContainsFunc(res.Msg.GetSessions(), func(session *vendorsv1.VendorSession) bool {
				return session.GetSessionId() == id && is(session)
			})
		}
	}
	switch how {
	case aloneWhole:
		testutil.Poll(t, "the whole answer", func() bool { return len(answerEntries(t, transcripts, id)) > 0 })
	case aloneOpen:
		testutil.Poll(t, "the mode reported after the text",
			listed(func(session *vendorsv1.VendorSession) bool { return session.GetPermissionMode() == "plan" }))
		closing := &vendorsv1.CloseSessionRequest{CommandId: "close-" + how, SessionId: id}
		if _, err := vendors.CloseSession(t.Context(), connect.NewRequest(closing)); err != nil {
			t.Fatalf("%s: close: %v", how, err)
		}
	default:
		testutil.Poll(t, "the session of the CLI that exited", listed(func(session *vendorsv1.VendorSession) bool {
			return session.GetState() == string(vendorstore.StateClosed)
		}))
		if len(entriesOf(t, transcripts, id, transcriptv1.TranscriptKind_TRANSCRIPT_KIND_NOTICE)) == 0 {
			t.Errorf("%s: no notice of the exit", how)
		}
	}
}

// requireTurnsOpenedAndEnded requires of each session's turn, as the Go store
// reads the journal, one start and one end.
func requireTurnsOpenedAndEnded(t *testing.T, dataDir string, turns map[string]string) {
	t.Helper()
	store, closeStore := goVendor(t, dataDir)
	defer closeStore()
	for id, turn := range turns {
		events, err := store.EventsSince(t.Context(), id, 0, 1000)
		if err != nil {
			t.Fatalf("events: %v", err)
		}
		var opened, ended int
		for i := range events {
			if events[i].Metadata.TurnID != turn {
				continue
			}
			switch events[i].Type {
			case string(vendorstore.VendorTurnStarted):
				opened++
			case string(vendorstore.VendorTurnEnded):
				ended++
			}
		}
		if opened != 1 || ended != 1 {
			t.Errorf("turn %s of session %s was opened %d and ended %d times", turn, id, opened, ended)
		}
	}
}

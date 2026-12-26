package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/secretstore"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendorstore"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

// TranscriptService: refusals, and every read of a stored transcript, locked,
// where neither host may show any protected text, and unlocked, where both must
// mask a stored secret alike. No case fetches an image: no test reaches the
// network, and core/crates/remoteimage has the proxy's own tests.

const (
	transcriptDone = "done"
	transcriptNone = "nobody"
	// The stored items, one of each kind that holds text.
	itemAsk, itemThink, itemCall, itemRun, itemChild, itemSay = "ask", "think", "call", "run", "child", "say"
	// transcriptTask ties the nested change to its subagent.
	transcriptTask = "task-7"
	// transcriptStored is stored in the secret store and written into every
	// kind of protected text. No detector knows it by its shape.
	transcriptStored = "plum-orchard-seven"
	transcriptImage  = "https://example.com/chart.png"
)

func transcriptCases() []contractCase {
	return []contractCase{
		{name: "transcript refusals", seed: seedKeyring, run: runTranscriptRefusals},
		{name: "a locked transcript shows metadata only", seed: seedTranscript, seededTables: true, run: runTranscriptLocked},
		{name: "a transcript masks a stored secret", seed: seedSecretTranscript, seededTables: true, run: runTranscriptUnlocked},
	}
}

// seedTranscript stores one closed session, which no host recovers or resumes,
// with content no unlocked read is asked of.
func seedTranscript(t *testing.T, dataDir string) {
	t.Helper()
	seedKeyring(t, dataDir)
	seedTranscriptSession(t, dataDir, func(id string) string { return "content " + id })
}

// seedSecretTranscript stores the same session with the secret in its texts, and
// the secret in the secret store.
func seedSecretTranscript(t *testing.T, dataDir string) {
	t.Helper()
	seedKeyring(t, dataDir)
	db := openGoStore(t, dataDir)
	secrets := secretstore.New(db.DB(), unlockedGo(t, db), secretsClock(), ids.NewSequence("transcript-secret-"))
	if _, _, err := secrets.PutSecret(t.Context(), "global", "", "token", "", []byte(transcriptStored)); err != nil {
		t.Fatalf("PutSecret: %v", err)
	}
	closeGoStore(t, db)
	const said = "the value is " + transcriptStored
	contents := map[string]any{
		itemAsk:   transcript.UserMessageContent{Text: said},
		itemThink: transcript.ReasoningContent{Text: said},
		itemCall:  transcript.ToolCallContent{Title: "Bash", Input: `{"command":"echo ` + transcriptStored + `"}`, Output: said},
		itemRun:   transcript.SubagentContent{Name: said, Description: said, Result: said},
		itemChild: transcript.FileChangeContent{Path: "/tmp/a.txt", Diff: "@@ -1 +1,2 @@\n-old\n+" + said + "\n+more\n"},
		itemSay: transcript.AssistantMessageContent{
			Text: said + "\n\n![chart](" + transcriptImage + ")\n\n![plain](http://example.com/plain.png)",
		},
	}
	seedTranscriptSession(t, dataDir, func(id string) string {
		data, err := json.Marshal(contents[id])
		if err != nil {
			t.Fatal(err)
		}
		return string(data)
	})
}

func seedTranscriptSession(t *testing.T, dataDir string, content func(id string) string) {
	t.Helper()
	exit := 0
	item := func(id, kind string, meta *vendorstore.ItemMetadata) *vendorstore.Event {
		return &vendorstore.Event{Type: vendorstore.TranscriptItemRecorded, Item: &vendorstore.Item{
			ID: id, TurnID: "t1", Kind: kind, Metadata: *meta, Content: []byte(content(id)), Raw: []byte("raw " + id),
		}}
	}
	results := runGo(t, dataDir, []vendorOp{
		createOp(&vendorstore.Session{
			ID: transcriptDone, Vendor: app.VendorClaude, AccountID: parityAccount, Role: parityRole, State: vendorstore.StateStarting,
		}),
		appendOp(transcriptDone, 1,
			&vendorstore.Event{Type: vendorstore.VendorTurnStarted, TurnID: "t1", State: vendorstore.StateRunning},
			item(itemAsk, vendorstore.KindUserMessage, &vendorstore.ItemMetadata{}),
			item(itemThink, vendorstore.KindReasoning, &vendorstore.ItemMetadata{}),
			item(itemCall, vendorstore.KindToolCall, &vendorstore.ItemMetadata{
				Tool: "Bash", Status: vendorstore.ToolSucceeded, ExitCode: &exit, DurationMillis: 1200,
			}),
			item(itemRun, vendorstore.KindSubagent, &vendorstore.ItemMetadata{
				Status: vendorstore.ToolSucceeded, TaskID: transcriptTask, StepCount: 1, DurationMillis: 3000,
			}),
			item(itemChild, vendorstore.KindFileChange, &vendorstore.ItemMetadata{
				TaskID: transcriptTask, ChangeKind: "modify", LinesAdded: 2, LinesRemoved: 1,
			}),
			item(itemSay, vendorstore.KindAssistantMessage, &vendorstore.ItemMetadata{Model: "claude-sonnet-4-6"}),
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

// runTranscriptUnlocked unlocks and makes the reads of the locked case.
func runTranscriptUnlocked(h *contractHost) {
	conn, client := h.transcriptClient()
	vaults := vaultv1connect.NewVaultServiceClient(conn.hc, probeBaseURL)
	contractCall(h, "unlock", vaults.Unlock, unlockWith(cheapvault.MasterPassword))
	// The Go host reads the stored secrets after it answered the unlock.
	testutil.Poll(h.t, "the stored secret to be masked", func() bool {
		res, err := client.TranscriptItem(h.context(), connect.NewRequest(
			&transcriptv1.TranscriptItemRequest{SessionId: transcriptDone, ItemId: itemSay}))
		return err == nil && !res.Msg.GetItem().GetEntry().GetContentLocked() &&
			!bytes.Contains(res.Msg.GetItem().GetContentJson(), []byte(transcriptStored))
	})
	readTranscript(h, conn, client)
	contractCall(h, "image not shown", client.ReadRemoteImage,
		&transcriptv1.ReadRemoteImageRequest{SessionId: transcriptDone, Src: "https://example.com/other.png"})
	contractCall(h, "image not allowed", client.ReadRemoteImage,
		&transcriptv1.ReadRemoteImageRequest{SessionId: transcriptDone, Src: "http://example.com/plain.png"})
	for _, id := range []string{itemAsk, itemThink, itemChild, itemSay} {
		contractCall(h, "detail of "+id, client.TranscriptItemDetail,
			&transcriptv1.TranscriptItemDetailRequest{SessionId: transcriptDone, ItemId: id, Full: true})
	}
	// The stored content is bytes, which the recording holds encoded: looked at here.
	for _, id := range []string{itemAsk, itemThink, itemCall, itemRun, itemChild, itemSay} {
		res := contractCall(h, "content of "+id, client.TranscriptItem,
			&transcriptv1.TranscriptItemRequest{SessionId: transcriptDone, ItemId: id})
		content := res.GetItem().GetContentJson()
		if !bytes.Contains(content, []byte("the value is ")) || bytes.Contains(content, []byte(transcriptStored)) {
			h.t.Errorf("%s: the %s host answered the content %s", id, h.kind, content)
		}
	}
	for _, o := range h.seen {
		if text := fmt.Sprint(o.Value); strings.Contains(text, transcriptStored) {
			h.t.Errorf("%s: the %s host showed the stored secret: %s", o.Step, h.kind, text)
		}
	}
}

func runTranscriptLocked(h *contractHost) {
	conn, client := h.transcriptClient()
	readTranscript(h, conn, client)
	contractCall(h, "image", client.ReadRemoteImage,
		&transcriptv1.ReadRemoteImageRequest{SessionId: transcriptDone, Src: transcriptImage})
}

// readTranscript makes every read of the seeded session but the images.
func readTranscript(h *contractHost, conn *contractConn, client transcriptv1connect.TranscriptServiceClient) {
	for _, topic := range []string{"transcript:" + transcriptDone, "transcript-delta:" + transcriptDone} {
		events := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: topic})
		h.record(topic, events.next())
	}
	contractCall(h, "page", client.TranscriptPage, &transcriptv1.TranscriptPageRequest{SessionId: transcriptDone})
	contractCall(h, "short page", client.TranscriptPage,
		&transcriptv1.TranscriptPageRequest{SessionId: transcriptDone, BeforeSequence: 6, Limit: 2})
	contractCall(h, "item", client.TranscriptItem, &transcriptv1.TranscriptItemRequest{SessionId: transcriptDone, ItemId: itemSay})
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
		&transcriptv1.TranscriptSubagentRowsRequest{SessionId: transcriptDone, SubagentItemId: itemRun})
	contractCall(h, "missing run", client.TranscriptSubagentRows,
		&transcriptv1.TranscriptSubagentRowsRequest{SessionId: transcriptDone, SubagentItemId: itemCall})
	contractCall(h, "detail", client.TranscriptItemDetail,
		&transcriptv1.TranscriptItemDetailRequest{SessionId: transcriptDone, ItemId: itemCall})
}

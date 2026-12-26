package main

import (
	"slices"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
)

// A steered message is a row of the transcript in fugue-hostd only (ADR 0018).

const stepSteeredSaid = " messages of the user"

// steeredGap pins the row the Go host does not store.
func steeredGap(step string) contractGap {
	return contractGap{
		step: step + stepSteeredSaid, goWant: `["` + contractHold + `"]`, rustWant: `["` + contractHold + `","contract more"]`,
	}
}

// readSteered is readSession for a session with a steered message. Its row
// shifts every later id and position, so the rest is compared without them, and
// what the user said on its own, oldest first.
func (h *contractHost) readSteered(conn *contractConn, step, id string) {
	h.t.Helper()
	list := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "vendor-sessions"})
	h.record(step+" list topic", list.next())
	transcripts := transcriptv1connect.NewTranscriptServiceClient(conn.hc, probeBaseURL)
	page, err := transcripts.TranscriptPage(h.context(), connect.NewRequest(&transcriptv1.TranscriptPageRequest{SessionId: id}))
	if err != nil {
		h.t.Fatalf("page: %v", err)
	}
	var said, others []any
	users := map[string]bool{}
	for _, entry := range page.Msg.GetEntries() {
		content := h.itemContent(transcripts, id, entry.GetItemId())
		if entry.GetKind() == transcriptv1.TranscriptKind_TRANSCRIPT_KIND_USER_MESSAGE {
			users[entry.GetItemId()] = true
			said = append(said, entry.GetView().GetText())
			continue
		}
		others = append(others, map[string]any{"entry": h.unplaced(entry), keyContent: content})
	}
	slices.Reverse(said)
	h.record(step+stepSteeredSaid, said)
	h.record(step+" other items", others)
	rows, err := transcripts.TranscriptRows(h.context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: id}))
	if err != nil {
		h.t.Fatalf("rows: %v", err)
	}
	var shown []any
	for _, item := range rows.Msg.GetItems() {
		if !users[item.GetItemId()] {
			shown = append(shown, h.unplaced(item))
		}
	}
	h.record(step+" rows of the rest", shown)
}

// itemContent is the content of one item, which is bytes on the wire.
func (h *contractHost) itemContent(transcripts transcriptv1connect.TranscriptServiceClient, session, item string) any {
	h.t.Helper()
	res, err := transcripts.TranscriptItem(h.context(), connect.NewRequest(
		&transcriptv1.TranscriptItemRequest{SessionId: session, ItemId: item}))
	if err != nil {
		h.t.Fatalf("item: %v", err)
	}
	raw := res.Msg.GetItem().GetContentJson()
	if len(raw) == 0 {
		return nil
	}
	content, err := decodeJSON(raw)
	if err != nil {
		h.t.Fatalf("content: %v", err)
	}
	return content
}

// unplaced is a message without the ids, positions and times a row has.
func (h *contractHost) unplaced(m proto.Message) any {
	h.t.Helper()
	fields, ok := messageJSON(h.t, m).(map[string]any)
	if !ok {
		h.t.Fatalf("%T is no object", m)
	}
	for _, name := range []string{"itemId", "turnId", keySequence, keyRevision, "createdAt", "updatedAt"} {
		delete(fields, name)
	}
	return fields
}

// steeredView is goView without the steered row and without the positions it
// shifts, on either host; readSteered pins the row itself.
func steeredView(t *testing.T, dataDir string) any {
	t.Helper()
	view, ok := goView(t, dataDir).(map[string]any)
	if !ok {
		t.Fatal("the stored view is no object")
	}
	sessions, ok := view["sessions"].([]any)
	if !ok {
		t.Fatal("the stored view has no sessions")
	}
	for _, listed := range sessions {
		session, ok := listed.(map[string]any)
		if !ok {
			t.Fatal("a stored session is no object")
		}
		delete(session, "last_sequence")
		for _, name := range []string{"events", "items"} {
			rows, ok := session[name].([]any)
			if !ok {
				t.Fatalf("a stored session has no %s", name)
			}
			session[name] = slices.DeleteFunc(rows, func(row any) bool {
				fields, ok := row.(map[string]any)
				if !ok {
					t.Fatalf("one of the %s is no object", name)
				}
				delete(fields, keySequence)
				content, ok := fields[keyContent].(string)
				return ok && strings.Contains(content, "contract more")
			})
		}
	}
	return view
}

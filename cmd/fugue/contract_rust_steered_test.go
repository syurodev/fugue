package main

import (
	"slices"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/host/v1/hostv1connect"
	transcriptv1 "github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/transcript/v1/transcriptv1connect"
)

// A steered message is a row of the transcript in fugue-hostd only (ADR 0018).

const (
	stepSteeredRow = " the steered row"
	steeredText    = "contract more"
)

// steeredRow is what fugue-hostd shows of the steered message: its entry, in the turn of the first
// message and after the shared items that preceded it, and its row.
const steeredRow = `[{"at":2,"content":{"Attachments":null,"Text":"contract more"},"entry":{"kind":"TRANSCRIPT_KIND_USER_MESSAGE",` +
	`"metadata":{"origin":"user"},"turnOrigin":"fugue","view":{"text":"contract more"}},"in_the_turn_of_the_first":true},` +
	`{"message":{"copiedLabel":"Copied","copyLabel":"Copy markdown","placeholder":"Loading…","text":"contract more",` +
	`"timeFull":"<full time>","timeLabel":"<time label>"},"spec":{"detailFailedLabel":"Could not load it.",` +
	`"detailLoadingLabel":"Loading…","label":"Called","object":"tool","opens":true,"tool":"tool","verb":"called"}}]`

// takeSteered says of the steered message in line, when it holds one, what the
// real CLI says when it takes it: that it started, and its replay, of which
// neither host makes a row.
func takeSteered(line string) bool {
	if !strings.Contains(line, steeredText) {
		return false
	}
	_, rest, _ := strings.Cut(line, `"uuid":"`)
	id, _, _ := strings.Cut(rest, `"`)
	emitFailureUXLine(`{"type":"command_lifecycle","command_uuid":"` + id + `","state":"started"}`)
	emitFailureUXLine(`{"type":"user","uuid":"` + id + `","isReplay":true,"message":{"role":"user","content":"` + steeredText + `"}}`)
	return true
}

// The bytes of an attachment go to the app client only. The Go host does not
// serve them at all, so this asks fugue-hostd alone.
func TestRustContractAttachmentBytesAreForTheAppOnly(t *testing.T) {
	t.Parallel()
	p, s, _ := vendorHost(t, flagControls)
	// The app is let through to the lookup, which finds no such session.
	for kind, want := range map[hostv1.ClientKind]connect.Code{
		hostv1.ClientKind_CLIENT_KIND_APP:            connect.CodeNotFound,
		hostv1.ClientKind_CLIENT_KIND_APP_BACKGROUND: connect.CodePermissionDenied,
		hostv1.ClientKind_CLIENT_KIND_CLI:            connect.CodePermissionDenied,
		hostv1.ClientKind_CLIENT_KIND_TUI:            connect.CodePermissionDenied,
	} {
		hc := probeHTTP(t, awaitServing(t, p, s.dataDir).SocketPath)
		hello := connect.NewRequest(helloAs(kind, "v1"))
		if _, err := hostv1connect.NewHostServiceClient(hc, probeBaseURL).Hello(t.Context(), hello); err != nil {
			t.Fatalf("%v: hello: %v", kind, err)
		}
		ask := &transcriptv1.ReadMessageAttachmentRequest{SessionId: "nobody", ItemId: "unknown-item"}
		_, err := transcriptv1connect.NewTranscriptServiceClient(hc, probeBaseURL).
			ReadMessageAttachment(t.Context(), connect.NewRequest(ask))
		if err == nil || connect.CodeOf(err) != want {
			t.Errorf("%v reads an attachment: %v, want %v", kind, err, want)
		}
	}
}

// servedTranscripts is the transcript service of the host p.
func servedTranscripts(t *testing.T, p *proc, s scratch) transcriptv1connect.TranscriptServiceClient {
	t.Helper()
	hc := probeHTTP(t, awaitServing(t, p, s.dataDir).SocketPath)
	hello := helloAs(hostv1.ClientKind_CLIENT_KIND_APP, "v1")
	if _, err := hostv1connect.NewHostServiceClient(hc, probeBaseURL).Hello(t.Context(), connect.NewRequest(hello)); err != nil {
		t.Fatalf("hello: %v", err)
	}
	return transcriptv1connect.NewTranscriptServiceClient(hc, probeBaseURL)
}

// pageEntries is the newest page of session id, newest first.
func pageEntries(
	t *testing.T, transcripts transcriptv1connect.TranscriptServiceClient, id string,
) []*transcriptv1.TranscriptEntry {
	t.Helper()
	page, err := transcripts.TranscriptPage(t.Context(), connect.NewRequest(&transcriptv1.TranscriptPageRequest{SessionId: id}))
	if err != nil {
		t.Fatalf("page: %v", err)
	}
	return page.Msg.GetEntries()
}

// entriesOf are the entries of kind in session id, oldest first.
func entriesOf(
	t *testing.T, transcripts transcriptv1connect.TranscriptServiceClient, id string, kind transcriptv1.TranscriptKind,
) []*transcriptv1.TranscriptEntry {
	t.Helper()
	var found []*transcriptv1.TranscriptEntry
	for _, entry := range pageEntries(t, transcripts, id) {
		if entry.GetKind() == kind {
			found = append(found, entry)
		}
	}
	slices.Reverse(found)
	return found
}

// answerEntries are the vendor's answers in session id, oldest first.
func answerEntries(
	t *testing.T, transcripts transcriptv1connect.TranscriptServiceClient, id string,
) []*transcriptv1.TranscriptEntry {
	t.Helper()
	return entriesOf(t, transcripts, id, transcriptv1.TranscriptKind_TRANSCRIPT_KIND_ASSISTANT_MESSAGE)
}

// steeredGap pins the row the Go host does not store.
func steeredGap(step string) contractGap {
	return contractGap{step: step + stepSteeredRow, goWant: `[]`, rustWant: steeredRow}
}

// readSteered is readSession for a session with a steered message. The shared
// entries, items and rows are recorded whole but for the positions its row
// shifts, and in their order, with what the page of rows says of its window.
// That row comes last, so that it takes no number of an id from them.
func (h *contractHost) readSteered(conn *contractConn, step, id string) {
	h.t.Helper()
	list := contractOpen(h, conn.host.Subscribe, &hostv1.SubscribeRequest{Topic: "vendor-sessions"})
	h.record(step+" list topic", list.next())
	transcripts := transcriptv1connect.NewTranscriptServiceClient(conn.hc, probeBaseURL)
	page, err := transcripts.TranscriptPage(h.context(), connect.NewRequest(&transcriptv1.TranscriptPageRequest{SessionId: id}))
	if err != nil {
		h.t.Fatalf("page: %v", err)
	}
	turn := ""
	for _, entry := range page.Msg.GetEntries() {
		if entry.GetView().GetText() == contractHold {
			turn = entry.GetTurnId()
		}
	}
	var shared []any
	steered := []any{}
	extra := ""
	for at, entry := range page.Msg.GetEntries() {
		content := h.itemContent(transcripts, id, entry.GetItemId())
		if entry.GetKind() == transcriptv1.TranscriptKind_TRANSCRIPT_KIND_USER_MESSAGE && entry.GetView().GetText() == steeredText {
			extra = entry.GetItemId()
			steered = append(steered, map[string]any{
				"at": at, "in_the_turn_of_the_first": entry.GetTurnId() == turn, "entry": h.unplaced(entry), keyContent: content,
			})
			continue
		}
		shared = append(shared, map[string]any{"entry": h.unmoved(entry), keyContent: content})
	}
	h.record(step+" items", shared)
	steered = append(steered, h.readRows(transcripts, step, id, extra)...)
	h.record(step+stepSteeredRow, steered)
}

// readRows records the page of rows without what belongs to the item extra, and
// returns the presentation of that item.
func (h *contractHost) readRows(transcripts transcriptv1connect.TranscriptServiceClient, step, id, extra string) []any {
	h.t.Helper()
	rows, err := transcripts.TranscriptRows(h.context(), connect.NewRequest(&transcriptv1.TranscriptRowsRequest{SessionId: id}))
	if err != nil {
		h.t.Fatalf("rows: %v", err)
	}
	var shown, top, own []any
	for _, item := range rows.Msg.GetItems() {
		if item.GetItemId() == extra {
			own = append(own, h.unplaced(item))
			continue
		}
		shown = append(shown, h.unmoved(item))
	}
	// A row of several items names none: only the steered message's own is left out.
	for _, row := range rows.Msg.GetRows() {
		if extra == "" || row.GetItemId() != extra {
			top = append(top, messageJSON(h.t, row))
		}
	}
	h.record(step+" rows", shown)
	h.record(step+" top rows", top)
	h.record(step+" window", map[string]any{
		"has_more":             rows.Msg.GetHasMore(),
		"next_before_sequence": rows.Msg.GetNextBeforeSequence(),
		"partial_turn":         rows.Msg.GetPartialTurn(),
	})
	return own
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

// unmoved is a message without the positions and times a row has.
func (h *contractHost) unmoved(m proto.Message) map[string]any {
	h.t.Helper()
	fields, ok := messageJSON(h.t, m).(map[string]any)
	if !ok {
		h.t.Fatalf("%T is no object", m)
	}
	for _, name := range []string{keySequence, keyRevision, keyCreatedAt, keyUpdatedAt} {
		delete(fields, name)
	}
	return fields
}

// unplaced is unmoved without the ids.
func (h *contractHost) unplaced(m proto.Message) any {
	h.t.Helper()
	fields := h.unmoved(m)
	delete(fields, "itemId")
	delete(fields, "turnId")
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
		// Placing the message is an event of its own, which holds no content.
		moved := steeredItems(t, session)
		for _, name := range []string{"events", "items"} {
			rows, ok := session[name].([]any)
			if !ok {
				t.Fatalf("a stored session has no %s", name)
			}
			session[name] = unsteered(t, rows, moved)
		}
	}
	return view
}

// unsteered is rows without their positions and without those that hold the
// steered message or are of an item in moved.
func unsteered(t *testing.T, rows []any, moved map[string]bool) []any {
	t.Helper()
	return slices.DeleteFunc(rows, func(row any) bool {
		fields, ok := row.(map[string]any)
		if !ok {
			t.Fatal("a stored row is no object")
		}
		delete(fields, keySequence)
		if named, held := fields["item_id"].(string); held && moved[named] {
			return true
		}
		content, held := fields[keyContent].(string)
		return held && strings.Contains(content, steeredText)
	})
}

// steeredItems are the ids of the items of session that hold the steered message.
func steeredItems(t *testing.T, session map[string]any) map[string]bool {
	t.Helper()
	items, ok := session["items"].([]any)
	if !ok {
		t.Fatal("a stored session has no items")
	}
	found := map[string]bool{}
	for _, row := range items {
		fields, ok := row.(map[string]any)
		if !ok {
			t.Fatal("one of the items is no object")
		}
		id, named := fields["id"].(string)
		content, ok := fields[keyContent].(string)
		if named && ok && strings.Contains(content, steeredText) {
			found[id] = true
		}
	}
	return found
}

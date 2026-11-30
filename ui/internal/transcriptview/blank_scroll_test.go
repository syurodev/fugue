package transcriptview

import (
	"fmt"
	"image"
	"strings"
	"testing"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/session"
)

func kindItem(id, turn, kind string, seq uint64, md *client.TranscriptMetadata, text string) *session.Item {
	return &session.Item{TranscriptItem: client.TranscriptItem{
		ItemID: id, TurnID: turn, Kind: kind, Sequence: seq, Revision: 1,
		Metadata: *md, View: client.TranscriptView{Text: text},
	}}
}

// draftSessionItems mirrors the session of FUG-131: per turn a user message,
// three unsupported_event notices, reasoning, an assistant reply, two quota
// rows, usage and a turn diff; the last turn adds a failed tool call.
func draftSessionItems() []*session.Item {
	var items []*session.Item
	seq := uint64(0)
	add := func(turn, kind string, md *client.TranscriptMetadata, text string) {
		seq++
		items = append(items, kindItem(fmt.Sprintf("%s-%d", turn, seq), turn, kind, seq, md, text))
	}
	for _, turn := range []string{"t1", "t2", "t3"} {
		add(turn, session.KindUserMessage, &client.TranscriptMetadata{}, "please look into the failing build")
		for range 3 {
			add(turn, kindNotice, &client.TranscriptMetadata{Code: "unsupported_event", Level: "info"}, "")
		}
		add(turn, kindReasoning, &client.TranscriptMetadata{}, "thinking about the build")
		reply := "paragraph"
		if turn == "t2" {
			reply = strings.Repeat("A long assistant reply that wraps over many lines. ", 60)
		}
		if turn == "t3" {
			add(turn, kindToolCall, &client.TranscriptMetadata{Tool: "ToolSearch", Status: "failed"}, "")
		}
		add(turn, kindAssistantMessage, &client.TranscriptMetadata{}, reply)
		add(turn, kindQuota, &client.TranscriptMetadata{Window: "5h", Used: 0.2}, "")
		add(turn, kindQuota, &client.TranscriptMetadata{Window: "7d", Used: 0.1}, "")
		add(turn, kindUsage, &client.TranscriptMetadata{InputTokens: 10, OutputTokens: 20}, "")
		add(turn, kindTurnDiff, &client.TranscriptMetadata{FilesModified: 1}, "")
	}
	return items
}

// TestLatestPillIgnoresTheCallersMinimumConstraints pins FUG-131: a host that
// hands the transcript tight constraints (a flexed slot child has Min equal to
// Max) must not stretch the "Latest" pill into a pane-sized box that hides the
// rows; the pill stays small and centered above the bottom edge.
func TestLatestPillIgnoresTheCallersMinimumConstraints(t *testing.T) {
	t.Parallel()
	h := newHarness(t, 800, 500, draftSessionItems())
	frame := func() {
		h.ops.Reset()
		h.env.Begin(h.now)
		gtx := h.context()
		gtx.Constraints.Min = image.Pt(h.width, h.height)
		LayoutWithCallbacks(h.env, gtx, h.st, h.items, Callbacks{})
		h.router.Frame(&h.ops)
	}
	frame()
	frame()
	h.st.ScrollTo(h.st.Offset() - 300)
	frame()
	if !h.st.LatestShown() {
		t.Fatalf("Latest is not shown after scrolling up (offset %d, following %v, rendered %d)", h.st.Offset(), h.st.Following(), h.st.Rendered())
	}
	r := h.st.LatestRect()
	if r.Dx() > 200 || r.Dy() > 100 {
		t.Fatalf("Latest pill is %dx%d, want a small pill (rect %v)", r.Dx(), r.Dy(), r)
	}
	if got := (r.Min.X + r.Max.X) / 2; got < 398 || got > 402 {
		t.Fatalf("Latest center x = %d, want 400 (rect %v)", got, r)
	}
	if r.Max.Y >= 500 || r.Max.Y < 400 {
		t.Fatalf("Latest rect %v is not just above the bottom edge", r)
	}
	if h.st.Rendered() == 0 {
		t.Fatal("no rows were drawn after the scroll")
	}
}

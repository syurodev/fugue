package appwin

import (
	"fmt"
	"image"
	"testing"

	"gioui.org/io/key"
	"gioui.org/layout"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/session"
)

const (
	cmdClear   = "/clear"
	histFirst  = "first prompt"
	histSecond = "second prompt"
	histThird  = "third prompt"
)

// historyFixture is a ready session with three earlier prompts in its
// transcript and a frame loop focused on its composer.
func historyFixture(t *testing.T) (*composerFixture, *frameRunner, func()) {
	t.Helper()
	fx := newComposerFixture(t, stateReady, client.Capability{})
	tr := session.NewTranscript("s1")
	items := make([]client.TranscriptItem, 0, 6)
	for i, text := range []string{histFirst, histSecond, histThird} {
		items = append(items,
			client.TranscriptItem{ItemID: fmt.Sprintf("u%d", i), Kind: session.KindUserMessage, Sequence: uint64(2*i + 1), Revision: 1, View: client.TranscriptView{Text: text}},
			client.TranscriptItem{ItemID: fmt.Sprintf("a%d", i), Kind: shotAssistantMessage, Sequence: uint64(2*i + 2), Revision: 1, View: client.TranscriptView{Text: "reply"}},
		)
	}
	tr.ApplyNewestPage(items)
	fx.sc.transcripts["s1"] = tr
	h := newFrameRunner(t)
	frame := func() {
		h.frame(t, image.Pt(600, 400), func(gtx *layout.Context) {
			fx.c.layout(h.env, gtx, fx.sc, fx.sc.open, true)
		})
	}
	h.focus(t, fx)
	frame()
	return fx, h, frame
}

func tapKey(h *frameRunner, name key.Name) {
	h.router.Queue(key.Event{Name: name, State: key.Press})
	h.router.Queue(key.Event{Name: name, State: key.Release})
}

func TestHistoryUpAndDownRecallThisSessionsPrompts(t *testing.T) {
	t.Parallel()
	fx, h, frame := historyFixture(t)
	st := fx.state()
	press := func(name key.Name) string {
		tapKey(h, name)
		frame()
		frame()
		return st.area.Text()
	}
	for _, want := range []string{histThird, histSecond, histFirst, histFirst} {
		if got := press(key.NameUpArrow); got != want {
			t.Fatalf("Up gave %q, want %q", got, want)
		}
	}
	for _, want := range []string{histSecond, histThird, ""} {
		if got := press(key.NameDownArrow); got != want {
			t.Fatalf("Down gave %q, want %q", got, want)
		}
	}
	if got := press(key.NameDownArrow); got != "" {
		t.Fatalf("Down on an empty input changed it to %q", got)
	}
}

func TestHistoryIgnoresTheKeysWhileTypingOrComposing(t *testing.T) {
	t.Parallel()
	fx, h, frame := historyFixture(t)
	st := fx.state()

	// Text in the input — what an IME composition or ordinary typing leaves
	// there — keeps the arrows for the editor and the IME's candidates.
	h.typeInto(st, "đang gõ")
	frame()
	frame()
	tapKey(h, key.NameUpArrow)
	frame()
	if got := st.area.Text(); got != "đang gõ" {
		t.Fatalf("Up replaced typed text with %q", got)
	}
}

func TestHistoryLeavesTheKeysToAnOpenSlashMenu(t *testing.T) {
	t.Parallel()
	fx, h, frame := historyFixture(t)
	st := fx.state()
	fx.sc.commandsFor("s1").ApplyList(client.Commands{Revision: 1, Groups: []client.CommandGroup{
		{Name: "vendor", Vendor: []string{"clear", "compact"}},
	}})
	h.typeInto(st, "/")
	frame()
	frame()
	if !st.menu.IsOpen() {
		t.Fatal("the slash menu did not open")
	}
	tapKey(h, key.NameUpArrow)
	frame()
	if got := st.area.Text(); got != "/" {
		t.Fatalf("Up with the menu open changed the draft to %q: the menu owns the arrows", got)
	}
}

func TestHistoryRecalledCommandDoesNotReopenTheSlashMenu(t *testing.T) {
	t.Parallel()
	fx, h, frame := historyFixture(t)
	st := fx.state()
	fx.sc.transcripts["s1"].ApplyNewestPage([]client.TranscriptItem{
		{ItemID: "u9", Kind: session.KindUserMessage, Sequence: 9, Revision: 1, View: client.TranscriptView{Text: cmdClear}},
	})
	tapKey(h, key.NameUpArrow)
	frame()
	frame()
	frame()
	if got := st.area.Text(); got != cmdClear {
		t.Fatalf("Up gave %q, want the recalled /clear", got)
	}
	if st.menu.IsOpen() {
		t.Fatal("a recalled command reopened the slash menu and would trap the history keys")
	}
}

func TestTranscriptUserPromptsSkipsTextlessMessages(t *testing.T) {
	t.Parallel()
	tr := session.NewTranscript("s1")
	tr.ApplyNewestPage([]client.TranscriptItem{
		{ItemID: "a", Kind: session.KindUserMessage, Sequence: 1, Revision: 1, View: client.TranscriptView{Text: "kept"}},
		{ItemID: "b", Kind: session.KindUserMessage, Sequence: 2, Revision: 1, ContentLocked: true},
		{ItemID: "c", Kind: shotAssistantMessage, Sequence: 3, Revision: 1, View: client.TranscriptView{Text: "reply"}},
	})
	got := tr.UserPrompts()
	if len(got) != 1 || got[0] != "kept" {
		t.Fatalf("UserPrompts = %v, want [kept]", got)
	}
}

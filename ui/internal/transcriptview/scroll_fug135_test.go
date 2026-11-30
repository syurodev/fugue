package transcriptview

import (
	"image"
	"testing"
	"time"

	"gioui.org/f32"
	"gioui.org/io/key"
	"gioui.org/io/pointer"

	"github.com/syurodev/fugue/pkg/client"

	"github.com/syurodev/fugue/ui/internal/session"
	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	fug135NoticeCode  = "unsupported_event"
	fug135NoticeLevel = "info"
)

func (h *harness) frameWithEnvEnd() {
	h.ops.Reset()
	h.env.Begin(h.now)
	gtx := h.context()
	gtx.Now = h.now
	h.env.TrackInput(gtx)
	Layout(h.env, gtx, h.st, h.items)
	h.env.FrameEnd(gtx)
	h.router.Frame(&h.ops)
	h.now = h.now.Add(time.Second / 60)
}

func TestScrollOverClickableCardAndCardStillClicks(t *testing.T) {
	t.Parallel()
	items := make([]*session.Item, 0, 24)
	items = append(items,
		kindItem("u1", "t1", session.KindUserMessage, 1, &client.TranscriptMetadata{}, "hello"),
		kindItem("n1", "t1", kindNotice, 2, &client.TranscriptMetadata{Code: fug135NoticeCode, Level: fug135NoticeLevel}, "first notice"),
		kindItem("n2", "t1", kindNotice, 3, &client.TranscriptMetadata{Code: fug135NoticeCode, Level: fug135NoticeLevel}, "second notice"),
		kindItem("r1", "t1", kindReasoning, 4, &client.TranscriptMetadata{}, "thinking"),
	)
	items = append(items, uniformItems(20, "pad")...)
	h := newHarness(t, 800, 500, items)
	h.frame()
	h.st.ScrollTo(0)
	h.frame()

	// Point inside the centered column over the first clickable notice group card.
	cardPt := image.Pt(100, 62)
	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Position: f32.Pt(float32(cardPt.X), float32(cardPt.Y)),
		Scroll:   f32.Pt(0, 60),
	})
	h.frame()
	if got := h.st.Offset(); got == 0 {
		t.Fatalf("scrolling over clickable notice card did not scroll (offset = %d)", got)
	}

	// Scroll back to top and click the notice group card to verify clicks still work.
	h.st.ScrollTo(0)
	h.frame()
	groupKey := buildDisplayRows(items)[1].key
	if h.st.list.Expanded(groupKey) {
		t.Fatal("notice group started expanded")
	}
	h.clickAt(cardPt)
	if !h.st.list.Expanded(groupKey) {
		t.Fatal("clicking notice card did not toggle expansion after scroll")
	}
}

func TestScrollInSlotMarginsOutsideCenteredColumn(t *testing.T) {
	t.Parallel()
	h := newHarness(t, 1200, 500, draftSessionItems())
	h.frame()
	h.frame()

	colMax := h.context().Dp(theme.TranscriptMeasure)
	padX := (1200 - colMax) / 2
	if padX <= 100 {
		t.Fatalf("expected wide margins around centered column, got padX=%d", padX)
	}

	before := h.st.Offset()
	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Position: f32.Pt(50, 200),
		Scroll:   f32.Pt(0, -80),
	})
	h.frame()
	if got := h.st.Offset(); got >= before {
		t.Fatalf("scrolling in left slot margin did not scroll up: before=%d after=%d", before, got)
	}

	mid := h.st.Offset()
	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Position: f32.Pt(1150, 200),
		Scroll:   f32.Pt(0, -80),
	})
	h.frameWithEnvEnd()
	h.frameWithEnvEnd()
	if got := h.st.Offset(); got >= mid {
		t.Fatalf("scrolling in right slot margin did not scroll up: mid=%d after=%d", mid, got)
	}

	// Scrollbar must sit at the slot's right edge (1200 - SpaceXXS), not at
	// the centered column's right edge (padX + colMax = 960).
	bar := h.st.ScrollBarRect()
	wantMaxX := 1200 - h.context().Dp(theme.SpaceXXS)
	if bar.Empty() || bar.Max.X != wantMaxX {
		t.Fatalf("scrollbar rect = %v, want Max.X == %d (slot right edge)", bar, wantMaxX)
	}
}

func TestLatestIconButtonCenteredWithDotAndTooltip(t *testing.T) {
	t.Parallel()
	items := append(uniformItems(30, "m"), runningTool("run-1", 31, "t-run"))
	h := newHarness(t, 800, 500, items)
	h.frameWithEnvEnd()
	h.frameWithEnvEnd()

	h.st.ScrollTo(0)
	h.frameWithEnvEnd()

	if !h.st.LatestShown() || !h.st.LatestDot() {
		t.Fatalf("Latest shown=%v dot=%v, want true, true", h.st.LatestShown(), h.st.LatestDot())
	}

	r := h.st.LatestRect()
	if r.Dx() != r.Dy() || r.Dx() == 0 || r.Dx() > 40 {
		t.Fatalf("Latest rect %v is not a compact round icon button (square <= 40px)", r)
	}
	if cx := (r.Min.X + r.Max.X) / 2; cx < 399 || cx > 401 {
		t.Fatalf("Latest center x = %d, want 400 (rect %v)", cx, r)
	}
	if r.Max.Y >= 500 || r.Max.Y < 440 {
		t.Fatalf("Latest rect %v is not centered just above bottom edge", r)
	}

	center := f32.Pt(float32(r.Min.X+r.Dx()/2), float32(r.Min.Y+r.Dy()/2))
	h.router.Queue(pointer.Event{Kind: pointer.Move, Source: pointer.Mouse, Position: center})
	h.frameWithEnvEnd()
	h.frameWithEnvEnd()
	h.now = h.now.Add(600 * time.Millisecond)
	h.frameWithEnvEnd()
	if got := h.env.TooltipText(); got != latestTooltip {
		t.Fatalf("Latest TooltipText = %q, want %q", got, latestTooltip)
	}
}

func TestLatestIconButtonKeyboardAccess(t *testing.T) {
	t.Parallel()
	h := newHarness(t, 800, 500, uniformItems(30, "m"))
	h.frameWithEnvEnd()
	h.frameWithEnvEnd()

	h.st.ScrollTo(0)
	h.frameWithEnvEnd()

	h.ops.Reset()
	h.env.Begin(h.now)
	fgtx := h.context()
	fgtx.Now = h.now
	h.env.TrackInput(fgtx)
	Layout(h.env, fgtx, h.st, h.items)
	fgtx.Execute(key.FocusCmd{Tag: h.st.LatestTag()})
	h.env.FrameEnd(fgtx)
	h.router.Frame(&h.ops)
	h.now = h.now.Add(time.Second / 60)

	h.router.Queue(key.Event{Name: key.NameReturn, State: key.Press})
	h.router.Queue(key.Event{Name: key.NameReturn, State: key.Release})
	h.frameWithEnvEnd()
	h.frameWithEnvEnd()
	if !h.st.Following() || h.st.LatestShown() {
		t.Fatalf("keyboard activation of Latest: following=%v shown=%v, want true, false", h.st.Following(), h.st.LatestShown())
	}
}

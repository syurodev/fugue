package kit

import (
	"image"
	"strings"
	"testing"

	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	testCompareLeft    = "On this machine"
	testCompareRight   = "In the file"
	testCompareSummary = "Summary"
)

func TestCompareViewMarksChangedAndWrapsLongValues(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	cv := NewCompareViewState()

	props := CompareViewProps{
		LeftTitle:  testCompareLeft,
		RightTitle: testCompareRight,
		Rows: []CompareRow{
			{Name: testCompareSummary, Left: "Short local summary", Right: "Short local summary", Changed: false},
			{
				Name:    "Body",
				Left:    strings.Repeat("local prose words ", 12),
				Right:   strings.Repeat("imported prose words ", 12),
				Changed: true,
			},
			{Name: "Keywords", Left: "", Right: "auth, token", Changed: true},
		},
	}

	h.frameSize(t, 480, 900)
	dims, err := cv.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatalf("CompareView.Layout: %v", err)
	}
	if dims.Size.X != 480 || dims.Size.Y <= 0 {
		t.Fatalf("unexpected CompareView dims: %+v", dims)
	}
	if len(cv.tags) < 2 {
		t.Fatalf("expected changed TagStates allocated, got %d", len(cv.tags))
	}

	// Narrower width wraps taller.
	h.frameSize(t, 280, 900)
	narrowDims, err := cv.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatalf("CompareView.Layout narrow: %v", err)
	}
	if narrowDims.Size.Y <= dims.Size.Y {
		t.Fatalf("expected narrower CompareView to wrap taller (%d <= %d)", narrowDims.Size.Y, dims.Size.Y)
	}
}

func TestCompareViewRendersSurfaceRowsWithoutOuterCard(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	th := theme.Light(h.env.Sh)
	h.env.Th = &th
	cv := NewCompareViewState()
	props := CompareViewProps{
		LeftTitle:  testCompareLeft,
		RightTitle: testCompareRight,
		Rows: []CompareRow{
			{Name: "Kind", Left: "fact", Right: "fact", Changed: false},
			{Name: testCompareSummary, Left: "Old", Right: "New", Changed: true},
		},
	}

	h.frameSize(t, 480, 400)
	paint.Fill(&h.ops, th.Chrome().CanvasBg)
	if _, err := cv.Layout(h.env, &h.gtx, props); err != nil {
		t.Fatalf("CompareView.Layout: %v", err)
	}
	img := h.shot(t, 480, 400)
	bg := th.Chrome().CanvasBg
	// Top-left corner sits on CanvasBg directly (no outer card border or fill).
	if got := img.RGBAAt(1, 1); got.R != bg.R || got.G != bg.G || got.B != bg.B {
		t.Fatalf("corner pixel = %v, want CanvasBg %v (no outer card)", got, bg)
	}
	// Right-edge padding of the unchanged row (no FillSoft card per row) stays CanvasBg.
	if got := img.RGBAAt(478, 36); got.R != bg.R || got.G != bg.G || got.B != bg.B {
		t.Fatalf("unchanged row margin pixel = %v, want CanvasBg %v", got, bg)
	}
	_ = image.Point{}
}

package kit

import (
	"image"
	"testing"

	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// FUG-134: a mode that auto-approves is drawn with the existing warning status
// color, on the composer chip and on its menu row; no new theme token.
func hasInk(img *image.RGBA, r image.Rectangle, want [3]uint8) bool {
	for y := r.Min.Y; y < r.Max.Y; y++ {
		for x := r.Min.X; x < r.Max.X; x++ {
			if p := img.RGBAAt(x, y); p.R == want[0] && p.G == want[1] && p.B == want[2] {
				return true
			}
		}
	}
	return false
}

func TestMenuItemWarningUsesWarningInk(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	th := theme.Light(h.env.Sh)
	h.env.Th = &th
	m := NewMenuState()
	m.Open()
	h.frameSize(t, 400, 300)
	paint.Fill(&h.ops, th.Chrome().SurfaceRaised)
	items := []MenuItem{{ID: "auto", Label: "Warned row", Warning: true}, {ID: "plain", Label: "Plain row"}}
	if _, err := m.Layout(h.env, &h.gtx, MenuProps{Items: items, Inline: true}); err != nil {
		t.Fatalf("lay the menu out: %v", err)
	}
	img := h.shot(t, 400, 300)
	w := th.Status().Warning
	want := [3]uint8{w.R, w.G, w.B}
	if !hasInk(img, m.lv[0].rect, want) {
		t.Fatalf("expected warning ink %v on the warned row", want)
	}
	if hasInk(img, m.lv[1].rect, want) {
		t.Fatal("the plain row must not use the warning ink")
	}
}

func TestComposerChipWarningUsesWarningInk(t *testing.T) {
	t.Parallel()
	for _, readOnly := range []bool{false, true} {
		h := newHarness(t)
		th := theme.Light(h.env.Sh)
		h.env.Th = &th
		st := NewComposerChipState()
		h.frameSize(t, 300, 60)
		paint.Fill(&h.ops, th.Chrome().SurfaceBase)
		props := ComposerChipProps{Icon: IconLock, Label: "Auto", Warning: true, ReadOnly: readOnly}
		var dims layout.Dimensions
		if _, err := st.Layout(h.env, &h.gtx, &props); err != nil {
			t.Fatalf("lay the chip out: %v", err)
		}
		dims = st.Measure(h.env, &h.gtx, &props)
		img := h.shot(t, 300, 60)
		w := th.Status().Warning
		if !hasInk(img, image.Rectangle{Max: dims.Size}, [3]uint8{w.R, w.G, w.B}) {
			t.Fatalf("readOnly=%v: expected warning ink %v on the chip", readOnly, w)
		}
		plain := ComposerChipProps{Icon: IconLock, Label: "Plan", ReadOnly: readOnly}
		h2 := newHarness(t)
		h2.env.Th = &th
		h2.frameSize(t, 300, 60)
		paint.Fill(&h2.ops, th.Chrome().SurfaceBase)
		if _, err := NewComposerChipState().Layout(h2.env, &h2.gtx, &plain); err != nil {
			t.Fatal(err)
		}
		if hasInk(h2.shot(t, 300, 60), image.Rectangle{Max: dims.Size}, [3]uint8{w.R, w.G, w.B}) {
			t.Fatalf("readOnly=%v: a plain chip must not use the warning ink", readOnly)
		}
	}
}

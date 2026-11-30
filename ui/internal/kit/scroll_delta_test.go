package kit

import (
	"image"
	"testing"
	"time"

	"gioui.org/f32"
	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/widget"

	"github.com/syurodev/fugue/ui/internal/theme"
)

func queueVerticalScroll(h *harness, t time.Duration, dy float32) {
	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Time:     t,
		Position: f32.Pt(100, 100),
		Scroll:   f32.Pt(0, dy),
	})
}

func TestScrollVirtualListTrackpadOneToOne(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	vl := NewVirtualListState()
	items := scrollItems(60)
	lay := func() {
		layVirtualFrames(t, h, vl, VirtualListProps{}, items, 200, 1, fixedRow(24))
	}
	lay()

	for i := range 10 {
		queueVerticalScroll(h, time.Duration(i+1)*16*time.Millisecond, 0.6)
		lay()
	}
	if got := vl.Offset(); got != 6 {
		t.Fatalf("after 10x0.6 trackpad deltas offset = %d, want 6", got)
	}

	for i := range 4 {
		queueVerticalScroll(h, time.Duration(20+i)*16*time.Millisecond, 2.75)
		lay()
	}
	if got := vl.Offset(); got != 17 {
		t.Fatalf("after +4x2.75 trackpad deltas offset = %d, want 17", got)
	}

	// A 10.0 px delta inside an active continuous trackpad stream must stay 1:1.
	queueVerticalScroll(h, 24*16*time.Millisecond, 10)
	lay()
	if got := vl.Offset(); got != 27 {
		t.Fatalf("after 10.0 inside trackpad stream offset = %d, want 27", got)
	}

	queueVerticalScroll(h, 25*16*time.Millisecond, 37)
	lay()
	if got := vl.Offset(); got != 64 {
		t.Fatalf("after +37 trackpad delta offset = %d, want 64", got)
	}
}

func TestScrollAreaTrackpadOneToOne(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	sa := NewScrollAreaState()
	lay := func() {
		h.frameSize(t, 200, 200)
		sa.Layout(h.env, &h.gtx, ScrollAreaProps{Axis: layout.Vertical}, func(_ *layout.Context) layout.Dimensions {
			return layout.Dimensions{Size: image.Pt(200, 1000)}
		})
		h.end()
	}
	lay()

	for i := range 10 {
		queueVerticalScroll(h, time.Duration(i+1)*16*time.Millisecond, 0.6)
		lay()
	}
	if got := sa.Offset(); got != 6 {
		t.Fatalf("after 10x0.6 trackpad deltas offset = %d, want 6", got)
	}

	queueVerticalScroll(h, 11*16*time.Millisecond, 10)
	lay()
	if got := sa.Offset(); got != 16 {
		t.Fatalf("after 10.0 inside trackpad stream offset = %d, want 16", got)
	}

	queueVerticalScroll(h, 12*16*time.Millisecond, 37)
	lay()
	if got := sa.Offset(); got != 53 {
		t.Fatalf("after +37 trackpad delta offset = %d, want 53", got)
	}
}

func TestScrollWheelNotchMovesByDocumentedStep(t *testing.T) {
	t.Parallel()

	for _, px := range []float32{1, 2} {
		t.Run(fmtPx(px), func(t *testing.T) {
			t.Parallel()
			h := newHarness(t)
			h.px = px
			vl := NewVirtualListState()
			items := scrollItems(80)
			lay := func() {
				layVirtualFrames(t, h, vl, VirtualListProps{}, items, 200, 1, fixedRow(24))
			}
			lay()

			wantStep := 3 * h.gtx.Sp(theme.TypeBody().Line)
			queueVerticalScroll(h, 100*time.Millisecond, 10*px)
			lay()
			if got := vl.Offset(); got != wantStep {
				t.Fatalf("VirtualList wheel notch offset = %d, want %d (px=%v)", got, wantStep, px)
			}

			sa := NewScrollAreaState()
			laySA := func() {
				h.frameSize(t, 200, 200)
				sa.Layout(h.env, &h.gtx, ScrollAreaProps{Axis: layout.Vertical}, func(_ *layout.Context) layout.Dimensions {
					return layout.Dimensions{Size: image.Pt(200, 2000)}
				})
				h.end()
			}
			laySA()
			queueVerticalScroll(h, 300*time.Millisecond, 10*px)
			laySA()
			if got := sa.Offset(); got != wantStep {
				t.Fatalf("ScrollArea wheel notch offset = %d, want %d (px=%v)", got, wantStep, px)
			}
		})
	}
}

func fmtPx(px float32) string {
	if px == 2 {
		return "2x"
	}
	return "1x"
}

func TestVirtualListScrollOverClickableRow(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	vl := NewVirtualListState()
	items := scrollItems(40)
	clicks := make([]widget.Clickable, len(items))
	clicked := false
	lay := func() {
		layVirtualFrames(t, h, vl, VirtualListProps{}, items, 200, 1, func(_ *Env, gtx *layout.Context, i int, _ VirtualItem, _ *VirtualItemState) layout.Dimensions {
			if clicks[i].Clicked(*gtx) {
				clicked = true
			}
			return clicks[i].Layout(*gtx, func(gtx layout.Context) layout.Dimensions {
				return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, 40)}
			})
		})
	}
	lay()

	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Position: f32.Pt(100, 20),
		Scroll:   f32.Pt(0, 48),
	})
	lay()
	if got := vl.Offset(); got != 48 {
		t.Fatalf("scrolling over clickable row offset = %d, want 48", got)
	}

	h.click(100, 20)
	lay()
	if !clicked {
		t.Fatal("clickable row did not receive click after scroll")
	}
}

func TestScrollAreaScrollOverClickableChild(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	sa := NewScrollAreaState()
	var btn widget.Clickable
	clicked := false
	lay := func() {
		h.frameSize(t, 200, 200)
		sa.Layout(h.env, &h.gtx, ScrollAreaProps{Axis: layout.Vertical}, func(gtx *layout.Context) layout.Dimensions {
			if btn.Clicked(*gtx) {
				clicked = true
			}
			return btn.Layout(*gtx, func(_ layout.Context) layout.Dimensions {
				return layout.Dimensions{Size: image.Pt(200, 600)}
			})
		})
		h.end()
	}
	lay()

	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Source:   pointer.Mouse,
		Position: f32.Pt(100, 20),
		Scroll:   f32.Pt(0, 48),
	})
	lay()
	if got := sa.Offset(); got != 48 {
		t.Fatalf("scrolling over clickable child offset = %d, want 48", got)
	}

	h.click(100, 20)
	lay()
	if !clicked {
		t.Fatal("clickable child did not receive click after scroll")
	}
}

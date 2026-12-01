package kit

import (
	"image"
	"image/color"
	"testing"

	"gioui.org/f32"
	"gioui.org/io/pointer"
	"gioui.org/layout"
)

const labelSendForTest = "Send (Enter)"

func chipRowItems() []ComposerChipItem {
	return []ComposerChipItem{
		{State: NewComposerChipState(), Shrink: true, Props: ComposerChipProps{
			Icon: IconCPU, Label: "claude-sonnet-4-5-20250929", Suffix: "· high", TrailingIcon: IconChevronsUpDown,
			Tooltip: "Claude · claude-sonnet-4-5-20250929 · effort high",
		}},
		{State: NewComposerChipState(), Props: ComposerChipProps{
			Icon: IconAppWindow, Prefix: "fsap ›", Label: "api", TrailingIcon: IconChevronsUpDown,
		}},
	}
}

func layoutChipRow(t *testing.T, h *harness, st *ComposerChipRowState, items []ComposerChipItem, w int) (ComposerChipRowResult, layout.Dimensions) {
	t.Helper()
	var res ComposerChipRowResult
	var dims layout.Dimensions
	h.frameSize(t, w, 60)
	h.env.TrackInput(&h.gtx)
	p := &ComposerChipRowProps{Items: items, FadeTo: color.NRGBA{A: 255}}
	dims = st.Measure(h.env, &h.gtx, p)
	var err error
	res, err = st.Layout(h.env, &h.gtx, p)
	if err != nil {
		t.Fatalf("layout chip row: %v", err)
	}
	h.env.FrameEnd(&h.gtx)
	h.end()
	return res, dims
}

func TestComposerChipRowStaysOneLineAndShrinksTheModelFirst(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipRowState()
	items := chipRowItems()

	wide, wdims := layoutChipRow(t, h, st, items, 900)
	if wide.Overflow || wide.Fade {
		t.Fatalf("wide row overflow=%v fade=%v, want neither", wide.Overflow, wide.Fade)
	}
	natural := wide.Widths[0]

	// Narrow enough to need the model's width but not the scroll.
	w := wide.Widths[1] + natural + h.gtx.Dp(4) - 40
	mid, mdims := layoutChipRow(t, h, st, items, w)
	if mid.Widths[0] >= natural {
		t.Fatalf("model chip kept %d px of %d: it must shrink first", mid.Widths[0], natural)
	}
	if mid.Overflow || mid.Fade {
		t.Fatalf("shrinking alone should fit: overflow=%v fade=%v", mid.Overflow, mid.Fade)
	}
	if mdims.Size.Y != wdims.Size.Y {
		t.Fatalf("row height %d vs %d: the row must stay one chip high", mdims.Size.Y, wdims.Size.Y)
	}
}

func TestComposerChipRowFadesAndScrollsWhenStillTooNarrow(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipRowState()
	items := chipRowItems()

	res, dims := layoutChipRow(t, h, st, items, 200)
	if !res.Overflow || !res.Fade {
		t.Fatalf("narrow row overflow=%v fade=%v, want both", res.Overflow, res.Fade)
	}
	if dims.Size.Y != h.gtx.Dp(24) {
		t.Fatalf("row height %d, want one chip row", dims.Size.Y)
	}

	// The scroll button sits at the right edge, vertically centered.
	h.click(float32(200-8), float32(dims.Size.Y/2))
	layoutChipRow(t, h, st, items, 200)
	if st.Offset() == 0 {
		t.Fatal("clicking the round button did not scroll the row")
	}
	for range 4 {
		h.click(float32(200-8), float32(dims.Size.Y/2))
		res, _ = layoutChipRow(t, h, st, items, 200)
	}
	if res.Fade {
		t.Fatal("the fade must go away once the row is scrolled to its end")
	}
}

func TestComposerChipRowWheelScrolls(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipRowState()
	items := chipRowItems()
	layoutChipRow(t, h, st, items, 200)
	h.router.Queue(pointer.Event{Kind: pointer.Scroll, Position: f32.Pt(60, 12), Scroll: f32.Pt(0, 30)})
	for range 4 {
		layoutChipRow(t, h, st, items, 200)
	}
	if st.Offset() == 0 {
		t.Fatal("the wheel did not scroll the chip row")
	}
}

func TestComposerChipRowClicksChipAndStillScrolls(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipRowState()
	items := chipRowItems()
	res, _ := layoutChipRow(t, h, st, items, 500)
	if len(res.Rects) < 2 {
		t.Fatalf("expected at least 2 chip rects, got %d", len(res.Rects))
	}

	// Click the first and second chips when visible without overflow.
	for i := range 2 {
		r := res.Rects[i]
		h.click(float32((r.Min.X+r.Max.X)/2), float32((r.Min.Y+r.Max.Y)/2))
		got, _ := layoutChipRow(t, h, st, items, 500)
		if got.Clicked != i {
			t.Fatalf("clicking chip %d returned Clicked=%d, want %d", i, got.Clicked, i)
		}
	}

	// Scrolling over a chip in an overflowing row still scrolls the row.
	res, _ = layoutChipRow(t, h, st, items, 200)
	r := res.Rects[0]
	h.router.Queue(pointer.Event{
		Kind:     pointer.Scroll,
		Position: f32.Pt(float32((r.Min.X+r.Max.X)/2), float32((r.Min.Y+r.Max.Y)/2)),
		Scroll:   f32.Pt(0, 30),
	})
	layoutChipRow(t, h, st, items, 200)
	if st.Offset() == 0 {
		t.Fatal("scrolling over a chip did not scroll the chip row")
	}
}

func TestIconButtonPrimaryRoundStatesDrawAndBlock(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewIconButtonState()
	props := IconButtonProps{Icon: IconArrowUp, Label: labelSendForTest, Variant: IconButtonPrimaryRound}
	var side image.Point
	for _, p := range []IconButtonProps{
		props,
		{Icon: IconArrowUp, Label: labelSendForTest, Variant: IconButtonPrimaryRound, Disabled: true},
		{Icon: IconArrowUp, Label: "Starting", Variant: IconButtonPrimaryRound, Busy: true},
		{Icon: IconSquare, Label: "Stop", Variant: IconButtonPrimaryRound, IconFilled: true},
	} {
		runFrame(t, h, func(gtx *layout.Context) {
			side = st.Measure(h.env, gtx, &p).Size
			if _, err := st.Layout(h.env, gtx, &p); err != nil {
				t.Fatalf("layout %q: %v", p.Label, err)
			}
		})
		if side.X != h.gtx.Dp(32) || side.Y != side.X {
			t.Fatalf("%q box %v, want 32dp square", p.Label, side)
		}
	}

	busy := props
	busy.Busy = true
	runFrame(t, h, func(gtx *layout.Context) { layoutIconButton(t, st, h, gtx, &busy) })
	h.click(16, 16)
	var clicked bool
	runFrame(t, h, func(gtx *layout.Context) { clicked = layoutIconButton(t, st, h, gtx, &busy) })
	if clicked {
		t.Fatal("a busy round button must not activate")
	}
}

func layoutIconButton(t *testing.T, st *IconButtonState, h *harness, gtx *layout.Context, p *IconButtonProps) bool {
	t.Helper()
	clicked, err := st.Layout(h.env, gtx, p)
	if err != nil {
		t.Fatalf("layout %q: %v", p.Label, err)
	}
	return clicked
}

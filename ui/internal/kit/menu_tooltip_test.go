package kit

import (
	"image"
	"testing"
	"time"

	"gioui.org/layout"
)

// FUG-134: a menu row can carry a tooltip, shown after the usual hover delay
// while the pointer is on that row and on no other.
func TestMenuRowTooltipShowsOnHoverOfThatRowOnly(t *testing.T) {
	t.Parallel()
	const tip = "Auto-approves actions; the vendor decides what still asks."
	h := newHarness(t)
	m := NewMenuState()
	items := []MenuItem{
		{ID: "plan", Label: "Row without tip"},
		{ID: "auto", Label: "Row with tip", Warning: true, Tooltip: tip},
	}
	p := MenuProps{Items: items, Anchor: image.Rect(10, 10, 60, 30)}
	m.Open()
	frame := func() {
		h.menuFrameWith(t, func(gtx *layout.Context) MenuResult {
			res, err := m.Layout(h.env, gtx, p)
			if err != nil {
				t.Fatalf("lay the menu out: %v", err)
			}
			h.env.FrameEnd(gtx)
			return res
		})
	}
	for range 30 {
		frame()
	}

	h.moveTo(itemCentre(m, 0, 0))
	frame()
	frame()
	h.now = h.now.Add(600 * time.Millisecond)
	frame()
	if got := h.env.TooltipText(); got != "" {
		t.Fatalf("tooltip on a row without one = %q, want none", got)
	}

	h.moveTo(itemCentre(m, 0, 1))
	frame()
	frame()
	h.now = h.now.Add(600 * time.Millisecond)
	frame()
	if got := h.env.TooltipText(); got != tip {
		t.Fatalf("tooltip on the auto row = %q, want %q", got, tip)
	}
}

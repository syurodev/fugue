package kit

import (
	"image"
	"image/color"

	"gioui.org/f32"
	"gioui.org/io/event"
	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/op/clip"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// ComposerChipRow, desktop-app §5 / FUG-121: the one-line row of ComposerChips
// inside the composer's input box. The row never wraps and its height is one
// chip. When the chips do not fit, the Shrink chip (the model) gives up width
// first, ending its label in an ellipsis; if the row still overflows it is
// clipped at the right edge under a fade, with a small round "›" button that
// scrolls it, and the wheel or trackpad scroll it too.

// chipShrinkFloor is the narrowest a Shrink chip is squeezed to before the row
// starts to scroll; it keeps a model name readable.
const chipShrinkFloor = theme.SidebarWidth * 5 / 8

// chipFadeWidth is the width of the fade over the clipped right edge.
const chipFadeWidth = 2 * theme.SpaceXXL

// labelMoreChips is the accessible name and tooltip of the scroll button.
const labelMoreChips = "Show more options"

// ComposerChipItem pairs one chip's state and properties for the row. Shrink
// marks the chip whose label is ellipsized first when the row is too narrow.
type ComposerChipItem struct {
	State  *ComposerChipState
	Props  ComposerChipProps
	Shrink bool
}

// ComposerChipRowProps are the per-frame properties of the row. FadeTo is the
// surface the row sits on: the clipped edge fades into it.
type ComposerChipRowProps struct {
	Items  []ComposerChipItem
	FadeTo color.NRGBA
}

// ComposerChipRowResult reports what the frame did: the clicked chip (-1 for
// none), whether the chips overflow the row, and whether the fade is drawn.
type ComposerChipRowResult struct {
	Clicked  int
	Overflow bool
	Fade     bool
	// Widths are the chip widths in px after shrinking, in item order.
	Widths []int
	// Rects are the chip boxes in the row's own coordinates, scroll applied,
	// so a menu or popover can anchor to its chip.
	Rects []image.Rectangle
}

// ComposerChipRowState is the long-lived state of one row: its scroll offset
// and the scroll button.
type ComposerChipRowState struct {
	tag    bool
	offset int
	more   *IconButtonState
	// maxOffset is the last frame's scroll limit, so the wheel clamps before
	// the next layout.
	maxOffset int
}

// NewComposerChipRowState builds the state for one row.
func NewComposerChipRowState() *ComposerChipRowState {
	return &ComposerChipRowState{more: NewIconButtonState()}
}

// Offset is the current horizontal scroll in px, for evidence.
func (s *ComposerChipRowState) Offset() int { return s.offset }

// MoreTag is the scroll button's input tag, for focus scripting and previews.
func (s *ComposerChipRowState) MoreTag() event.Tag { return s.more.Tag() }

// Measure returns the row's box: the full available width and one chip high.
func (s *ComposerChipRowState) Measure(_ *Env, gtx *layout.Context, _ *ComposerChipRowProps) layout.Dimensions {
	return layout.Dimensions{Size: image.Pt(gtx.Constraints.Max.X, chipRowHeight(gtx))}
}

func chipRowHeight(gtx *layout.Context) int {
	return max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
}

func chipNaturalWidth(env *Env, gtx *layout.Context, it *ComposerChipItem) int {
	local := *gtx
	local.Constraints.Max.X = 1 << 20
	return it.State.Measure(env, &local, &it.Props).Size.X
}

// chipRowWidths gives every chip its width: natural, except that a Shrink chip
// takes the overflow, down to chipShrinkFloor.
func chipRowWidths(env *Env, gtx *layout.Context, items []ComposerChipItem, avail int) ([]int, int) {
	gap := gtx.Dp(theme.SpaceXS)
	widths := make([]int, len(items))
	total := gap * max(len(items)-1, 0)
	for i := range items {
		widths[i] = chipNaturalWidth(env, gtx, &items[i])
		total += widths[i]
	}
	over := total - avail
	if over <= 0 {
		return widths, total
	}
	for i := range items {
		if !items[i].Shrink {
			continue
		}
		floor := min(widths[i], gtx.Dp(chipShrinkFloor))
		shrunk := max(widths[i]-over, floor)
		total -= widths[i] - shrunk
		widths[i] = shrunk
	}
	return widths, total
}

// Layout draws the row at the current offset.
func (s *ComposerChipRowState) Layout(env *Env, gtx *layout.Context, p *ComposerChipRowProps) (ComposerChipRowResult, error) {
	res := ComposerChipRowResult{Clicked: -1}
	if len(p.Items) == 0 {
		return res, nil
	}
	w, h := gtx.Constraints.Max.X, chipRowHeight(gtx)
	box := image.Rect(0, 0, w, h)
	widths, content := chipRowWidths(env, gtx, p.Items, w)
	res.Widths = widths
	res.Overflow = content > w
	s.maxOffset = max(content-w, 0)
	s.pollScroll(gtx)
	s.offset = min(max(s.offset, 0), s.maxOffset)

	res.Rects = make([]image.Rectangle, len(p.Items))
	if err := s.layoutChips(env, gtx, p, &res, h, box); err != nil {
		return res, err
	}
	res.Fade = res.Overflow && s.offset < s.maxOffset
	if res.Fade {
		if err := s.layoutFade(env, gtx, p, w, h); err != nil {
			return res, err
		}
	}
	return res, nil
}

// layoutChips draws the chips side by side at the scroll offset, clipped to
// the row, and records their boxes and the clicked one in res.
func (s *ComposerChipRowState) layoutChips(env *Env, gtx *layout.Context, p *ComposerChipRowProps, res *ComposerChipRowResult, h int, box image.Rectangle) error {
	var firstErr error
	gap := gtx.Dp(theme.SpaceXS)
	defer clip.Rect(box).Push(gtx.Ops).Pop()
	// Register &s.tag on the row's clip before laying out the chips so it sits
	// as the ancestor hitNode; clicks/hover hit the chips and pointer.Scroll
	// falls through to the row.
	event.Op(gtx.Ops, &s.tag)
	x := -s.offset
	for i := range p.Items {
		it := &p.Items[i]
		l := *gtx
		l.Constraints = layout.Constraints{Max: image.Pt(res.Widths[i], h)}
		env.Offset(gtx, image.Pt(x, 0), func(_ *layout.Context) {
			clicked, err := it.State.Layout(env, &l, &it.Props)
			if err != nil && firstErr == nil {
				firstErr = err
			}
			if clicked && res.Clicked < 0 {
				res.Clicked = i
			}
		})
		res.Rects[i] = image.Rect(x, 0, x+res.Widths[i], h)
		x += res.Widths[i] + gap
	}
	return firstErr
}

// layoutFade draws the edge fade and the scroll button over the clipped end.
func (s *ComposerChipRowState) layoutFade(env *Env, gtx *layout.Context, p *ComposerChipRowProps, w, h int) error {
	fw := min(gtx.Dp(chipFadeWidth), w)
	r := image.Rect(w-fw, 0, w, h)
	transparent := p.FadeTo
	transparent.A = 0
	st := clip.Rect(r).Push(gtx.Ops)
	paint.LinearGradientOp{
		Stop1: f32.Pt(float32(w-fw), 0), Stop2: f32.Pt(float32(w), 0),
		Color1: transparent, Color2: p.FadeTo,
	}.Add(gtx.Ops)
	paint.PaintOp{}.Add(gtx.Ops)
	st.Pop()

	props := &IconButtonProps{
		Icon: IconChevronRight, Label: labelMoreChips, Variant: IconButtonSecondary,
		Size: SizeXS, Round: true,
	}
	side := s.more.Measure(env, gtx, props).Size
	var err error
	var clicked bool
	env.Offset(gtx, image.Pt(w-side.X, (h-side.Y)/2), func(g *layout.Context) {
		clicked, err = s.more.Layout(env, g, props)
	})
	if err != nil {
		return err
	}
	if clicked {
		s.offset = min(s.offset+max(w*3/5, 1), s.maxOffset)
	}
	return nil
}

// pollScroll applies the wheel and trackpad scroll over the row. Its event.Op
// is registered as the ancestor hitNode in layoutChips before the chips draw,
// so clicks hit the chips while scroll falls through to the row.
func (s *ComposerChipRowState) pollScroll(gtx *layout.Context) {
	f := pointer.Filter{
		Target: &s.tag, Kinds: pointer.Enter | pointer.Leave | pointer.Cancel | pointer.Scroll,
		ScrollX: pointer.ScrollRange{Min: -scrollUnit, Max: scrollUnit},
		ScrollY: pointer.ScrollRange{Min: -scrollUnit, Max: scrollUnit},
	}
	for {
		e, ok := gtx.Event(f)
		if !ok {
			return
		}
		pe, isPtr := e.(pointer.Event)
		if !isPtr || pe.Kind != pointer.Scroll {
			continue
		}
		d := int(pe.Scroll.X)
		if d == 0 {
			d = int(pe.Scroll.Y)
		}
		s.offset = min(max(s.offset+d, 0), s.maxOffset)
	}
}

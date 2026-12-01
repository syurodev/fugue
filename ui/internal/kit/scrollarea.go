package kit

import (
	"image"
	"image/color"
	"time"

	"gioui.org/f32"
	"gioui.org/io/event"
	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/op"
	"gioui.org/op/clip"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/motion"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// scrollIdleDelay is how long the ScrollArea bar stays visible after the last
// scroll event when the pointer is not hovering (§6.29).
const scrollIdleDelay = time.Second

// scrollUnit bounds one scroll event's range on pointer.Filter.
const scrollUnit = 1 << 24

// ScrollAreaProps configures a non-virtualized ScrollArea (§6.29).
type ScrollAreaProps struct {
	Axis         layout.Axis
	FollowBottom bool
	// OverflowCue keeps the bar visible, and fades the viewport edge where
	// unseen content remains, for as long as the content overflows. It is
	// opt-in: §6.29 specifies a transient bar, so only an area whose content
	// gates a decision (the approval card) turns it on. The cue is a bar plus a
	// fade, with no animation to lose under reduced motion.
	OverflowCue bool
	// CueSurface is the opaque surface behind the area; the edge fade
	// resolves into it. Required when OverflowCue is set.
	CueSurface color.NRGBA
}

// scrollBar holds the shared idle timer and bar motion for ScrollArea and
// VirtualList (§6.26, §6.29).
type scrollBar struct {
	// persistent keeps the bar shown while the content overflows (OverflowCue).
	persistent bool
	hovered    bool
	lastAct    time.Time
	barA       motion.Follower
	barAlpha   float32
	rect       image.Rectangle
}

func newScrollBar() scrollBar {
	return scrollBar{barA: motion.NewFollower(motion.Snappy())}
}

func (b *scrollBar) idleRemaining(env *Env, scrolled bool) time.Duration {
	if scrolled {
		b.lastAct = env.Now()
	}
	if b.lastAct.IsZero() {
		return 0
	}
	rem := b.lastAct.Add(scrollIdleDelay).Sub(env.Now())
	if rem < 0 {
		return 0
	}
	return rem
}

func (b *scrollBar) stepAndDraw(env *Env, gtx *layout.Context, tag event.Tag, outSize image.Point, contentLen, viewLen, offset, maxOffset int, axis layout.Axis, scrolled bool) {
	canScroll := maxOffset > 0
	active := canScroll && (b.persistent || b.hovered || env.previewHover(tag) || b.idleRemaining(env, scrolled) > 0)
	if active && !b.persistent && !b.hovered && !b.lastAct.IsZero() {
		env.Driver.WakeAt(b.lastAct.Add(scrollIdleDelay))
	}
	b.barAlpha = followSmooth(env, &b.barA, boolFloat(active))
	if canScroll && b.barAlpha > 0 {
		b.rect = drawScrollBar(env, gtx, outSize, contentLen, viewLen, offset, maxOffset, axis, b.barAlpha)
		return
	}
	b.rect = image.Rectangle{}
}

func drawScrollBar(env *Env, gtx *layout.Context, outSize image.Point, contentLen, viewLen, offset, maxOffset int, axis layout.Axis, alpha float32) image.Rectangle {
	thick := gtx.Dp(theme.SpaceXS)
	margin := gtx.Dp(theme.SpaceXXS)
	minThumb := gtx.Dp(theme.SpaceXXL)
	c := fade(env.Th.Chrome().FgSubtle, alpha)
	if axis == layout.Vertical {
		track := max(outSize.Y-2*margin, thick)
		thumbH := min(track, max(minThumb, track*viewLen/max(contentLen, 1)))
		y := margin + thumbOffset(offset, maxOffset, track-thumbH)
		r := image.Rect(outSize.X-margin-thick, y, outSize.X-margin, y+thumbH)
		paint.FillShape(gtx.Ops, c, clip.UniformRRect(r, thick/2).Op(gtx.Ops))
		return r
	}
	track := max(outSize.X-2*margin, thick)
	thumbW := min(track, max(minThumb, track*viewLen/max(contentLen, 1)))
	x := margin + thumbOffset(offset, maxOffset, track-thumbW)
	r := image.Rect(x, outSize.Y-margin-thick, x+thumbW, outSize.Y-margin)
	paint.FillShape(gtx.Ops, c, clip.UniformRRect(r, thick/2).Op(gtx.Ops))
	return r
}

// ScrollAreaState holds the scroll offset, idle timer and bar motion of one
// ScrollArea.
type ScrollAreaState struct {
	tag       bool
	offset    int
	maxOffset int
	following bool
	followSet bool
	bar       scrollBar
	accum     scrollAccum
}

// NewScrollAreaState builds a ScrollAreaState at offset 0.
func NewScrollAreaState() *ScrollAreaState {
	return &ScrollAreaState{bar: newScrollBar()}
}

// Tag returns the scroll area's event tag.
func (s *ScrollAreaState) Tag() event.Tag { return &s.tag }

// Offset returns the current scroll offset in px.
func (s *ScrollAreaState) Offset() int { return s.offset }

// SetOffset moves the scroll offset and stops FollowBottom when moving away
// from the end.
func (s *ScrollAreaState) SetOffset(v int) {
	s.offset = max(v, 0)
	s.accum.reset()
	s.following = s.maxOffset > 0 && s.offset >= s.maxOffset
}

// Following reports whether the area is currently pinned to the bottom.
func (s *ScrollAreaState) Following() bool { return s.following }

// BarAlpha reports the current scrollbar opacity in [0, 1].
func (s *ScrollAreaState) BarAlpha() float32 { return s.bar.barAlpha }

// BarRect returns the last-frame scrollbar rect in viewport coordinates.
func (s *ScrollAreaState) BarRect() image.Rectangle { return s.bar.rect }

// Layout lays out content inside a clipped viewport on p.Axis, handles scroll
// and hover events (unless an enclosing ScrollArea already owns p.Axis), and
// draws a thin radius.full bar that fades in on scroll or hover and out after
// ~1 s idle (§6.29).
func (s *ScrollAreaState) Layout(env *Env, gtx *layout.Context, p ScrollAreaProps, content func(*layout.Context) layout.Dimensions) layout.Dimensions {
	if p.FollowBottom && !s.followSet {
		s.following = true
		s.followSet = true
	}

	axisIdx := axisIndex(p.Axis)
	nested := env.scrollAxes[axisIdx]
	env.scrollAxes[axisIdx] = true
	defer func() { env.scrollAxes[axisIdx] = nested }()

	call, cdims := recordScrollContent(gtx, p.Axis, content)
	outSize, contentLen, viewLen := scrollViewport(gtx.Constraints.Max, cdims.Size, p.Axis)
	s.maxOffset = max(0, contentLen-viewLen)

	scrolled := false
	registerEvent := !nested && outSize.X > 0 && outSize.Y > 0
	if registerEvent {
		scrolled = s.pollEvents(env, gtx, p.Axis)
	}
	s.updateOffset(p.FollowBottom)
	s.drawClipped(env, gtx, call, outSize, contentLen, viewLen, p.Axis, scrolled, registerEvent, p.OverflowCue, p.CueSurface)
	return layout.Dimensions{Size: outSize}
}

func axisIndex(axis layout.Axis) int {
	if axis == layout.Vertical {
		return 1
	}
	return 0
}

func recordScrollContent(gtx *layout.Context, axis layout.Axis, content func(*layout.Context) layout.Dimensions) (op.CallOp, layout.Dimensions) {
	m := op.Record(gtx.Ops)
	cg := *gtx
	if axis == layout.Vertical {
		cg.Constraints = layout.Constraints{Min: image.Pt(gtx.Constraints.Min.X, 0), Max: image.Pt(gtx.Constraints.Max.X, 1<<20)}
	} else {
		cg.Constraints = layout.Constraints{Min: image.Pt(0, gtx.Constraints.Min.Y), Max: image.Pt(1<<20, gtx.Constraints.Max.Y)}
	}
	dims := content(&cg)
	return m.Stop(), dims
}

func scrollViewport(maxPt, contentPt image.Point, axis layout.Axis) (outSize image.Point, contentLen, viewLen int) {
	if maxPt.X <= 0 || maxPt.Y <= 0 {
		return contentPt, contentPt.Y, contentPt.Y
	}
	if axis == layout.Horizontal {
		return image.Pt(min(contentPt.X, maxPt.X), maxPt.Y), contentPt.X, maxPt.X
	}
	return image.Pt(maxPt.X, min(contentPt.Y, maxPt.Y)), contentPt.Y, maxPt.Y
}

func (s *ScrollAreaState) updateOffset(followBottom bool) {
	if followBottom && s.following {
		s.offset = s.maxOffset
	}
	clamped := min(max(s.offset, 0), s.maxOffset)
	if clamped != s.offset {
		s.accum.reset()
	}
	s.offset = clamped
	if followBottom && s.offset >= s.maxOffset {
		s.following = true
	}
}

func (s *ScrollAreaState) drawClipped(env *Env, gtx *layout.Context, call op.CallOp, outSize image.Point, contentLen, viewLen int, axis layout.Axis, scrolled, registerEvent, cue bool, surface color.NRGBA) {
	// The paint clip is widened on the cross axis by the §3.4 ring allowance
	// (FUG-108): a control that spans its column is drawn flush with the clip
	// edge, and without the widening its outer focus ring loses the sides.
	// Content never moves — only ring ink becomes visible. The clip stack
	// intersects with the enclosing surface, so the widened rect can never
	// escape the parent (an island, card or panel) onto a neighbour, and the
	// scrollbar, drawn after the content on top, is never covered. Callers
	// whose parent has no room (the TextArea's inner rect) clip the widened
	// rect back themselves, exactly as before the widening; nothing
	// ring-bearing lives inside those, so no ring needs the inset fallback.
	area := clip.Rect(ringClip(image.Rectangle{Max: outSize}, dialogRing(gtx), axis)).Push(gtx.Ops)
	if registerEvent {
		// Register &s.tag directly inside area before replaying children so
		// it sits as the ancestor hitNode; pointer.Scroll falls through
		// clickable children to the scroll container.
		event.Op(gtx.Ops, &s.tag)
	}
	shift := image.Pt(0, -s.offset)
	if axis == layout.Horizontal {
		shift = image.Pt(-s.offset, 0)
	}
	off := op.Offset(shift).Push(gtx.Ops)
	call.Add(gtx.Ops)
	off.Pop()

	s.bar.persistent = cue
	if cue {
		drawEdgeFades(gtx, surface, outSize, s.offset, s.maxOffset, axis)
	}
	s.bar.stepAndDraw(env, gtx, &s.tag, outSize, contentLen, viewLen, s.offset, s.maxOffset, axis, scrolled)
	area.Pop()
}

// ringClip widens r on the cross axis by ring on both sides and leaves the
// scroll axis exact, so scrolling still clips at the viewport edge the way it
// did before the ring allowance (FUG-108).
func ringClip(r image.Rectangle, ring int, axis layout.Axis) image.Rectangle {
	if axis == layout.Vertical {
		return image.Rect(r.Min.X-ring, r.Min.Y, r.Max.X+ring, r.Max.Y)
	}
	return image.Rect(r.Min.X, r.Min.Y-ring, r.Max.X, r.Max.Y+ring)
}

func (s *ScrollAreaState) pollEvents(env *Env, gtx *layout.Context, axis layout.Axis) bool {
	filter := scrollFilter(&s.tag, axis)
	scrolled := false
	for {
		e, ok := gtx.Event(filter)
		if !ok {
			return scrolled
		}
		pe, isPtr := e.(pointer.Event)
		if !isPtr {
			continue
		}
		if s.handlePointer(env, gtx, pe, axis) {
			scrolled = true
		}
	}
}

func scrollFilter(tag event.Tag, axis layout.Axis) pointer.Filter {
	f := pointer.Filter{Target: tag, Kinds: pointer.Enter | pointer.Leave | pointer.Cancel | pointer.Scroll}
	if axis == layout.Vertical {
		f.ScrollY = pointer.ScrollRange{Min: -scrollUnit, Max: scrollUnit}
	} else {
		f.ScrollX = pointer.ScrollRange{Min: -scrollUnit, Max: scrollUnit}
	}
	return f
}

func (s *ScrollAreaState) handlePointer(env *Env, gtx *layout.Context, pe pointer.Event, axis layout.Axis) bool {
	if pe.Kind == pointer.Enter {
		s.bar.hovered = true
		return false
	}
	if pe.Kind == pointer.Leave || pe.Kind == pointer.Cancel {
		s.bar.hovered = false
		return false
	}
	if pe.Kind != pointer.Scroll {
		return false
	}
	delta := s.accum.step(gtx, pe, axis)
	if delta == 0 {
		return false
	}
	if delta < 0 {
		s.following = false
	}
	s.offset += delta
	s.bar.lastAct = env.Now()
	return true
}

func thumbOffset(offset, maxOffset, slack int) int {
	if maxOffset <= 0 || slack <= 0 {
		return 0
	}
	return slack * offset / maxOffset
}

// MoreBefore reports whether content remains unseen before the viewport.
func (s *ScrollAreaState) MoreBefore() bool { return s.offset > 0 }

// MoreAfter reports whether content remains unseen after the viewport.
func (s *ScrollAreaState) MoreAfter() bool { return s.offset < s.maxOffset }

// drawEdgeFades fades each viewport edge that still hides content into the
// surface behind. The fade shrinks with the unseen distance, so it ends at
// the end of the content without a timer.
func drawEdgeFades(gtx *layout.Context, surface color.NRGBA, outSize image.Point, offset, maxOffset int, axis layout.Axis) {
	if maxOffset <= 0 {
		return
	}
	span := outSize.Y
	if axis == layout.Horizontal {
		span = outSize.X
	}
	depth := min(gtx.Dp(theme.SpaceXXL), span/2)
	if depth <= 0 {
		return
	}
	transparent := surface
	transparent.A = 0
	for _, e := range [2]struct {
		unseen int
		end    bool
	}{{offset, false}, {maxOffset - offset, true}} {
		h := min(depth, e.unseen)
		if h <= 0 {
			continue
		}
		a := float32(h) / float32(depth)
		var r image.Rectangle
		var from, to f32.Point
		switch {
		case axis == layout.Vertical && !e.end:
			r, from, to = image.Rect(0, 0, outSize.X, h), f32.Pt(0, 0), f32.Pt(0, float32(h))
		case axis == layout.Vertical:
			r, from, to = image.Rect(0, outSize.Y-h, outSize.X, outSize.Y), f32.Pt(0, float32(outSize.Y)), f32.Pt(0, float32(outSize.Y-h))
		case !e.end:
			r, from, to = image.Rect(0, 0, h, outSize.Y), f32.Pt(0, 0), f32.Pt(float32(h), 0)
		default:
			r, from, to = image.Rect(outSize.X-h, 0, outSize.X, outSize.Y), f32.Pt(float32(outSize.X), 0), f32.Pt(float32(outSize.X-h), 0)
		}
		st := clip.Rect(r).Push(gtx.Ops)
		paint.LinearGradientOp{Stop1: from, Stop2: to, Color1: fade(surface, a), Color2: transparent}.Add(gtx.Ops)
		paint.PaintOp{}.Add(gtx.Ops)
		st.Pop()
	}
}

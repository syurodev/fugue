package kit

import (
	"errors"
	"fmt"
	"image"
	"image/color"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// IconButton, ui-kit §6.3: one icon centered on a size.control square with
// radius.md — never smaller than size.hit.min, whatever the glyph. Variants
// are ghost (the default), secondary and bordered; the toggled state for
// pinning and follow buttons rests on SelectedWash (§4.1) and fades in and
// out. It has the §4.1 states, the keyboard behavior and the §3.7 motion of
// Button: fills on Snappy, press shrink with ripple, ring fade. Label is
// required: it is the accessible name — Gio v0.10.3 exposes no
// accessibility tree, so the kit carries the name for it and for the
// tooltip that will point at this control (UK-05). Like Button it draws its
// ring outside its box, so no parent may clip it — except the app chrome
// buttons, whose FocusWash option swaps the ring for the hover wash (§3.4,
// FUG-109).

// IconButtonVariant is the visual variant (§6.3): ghost is the default
// toolbar icon button, secondary gives it the tinted box, bordered the faint
// border.
type IconButtonVariant int

// The §6.3 variants.
const (
	IconButtonGhost IconButtonVariant = iota // the default
	IconButtonSecondary
	IconButtonBordered
	// IconButtonPrimaryRound is the circular primary action of a composer:
	// Action fill and ActionFg glyph, the shape of Send and Stop. It reuses
	// the primary button colors, so it adds no token.
	IconButtonPrimaryRound
)

// IconButtonProps are the per-frame, caller-owned properties (UK-02).
// Toggled marks a pinned or following control; Label must be non-empty —
// it is the accessible name and the later tooltip text. Size is the
// control token of the square, md by default.
type IconButtonProps struct {
	Icon           IconName
	Label          string
	Shortcut       Shortcut
	Variant        IconButtonVariant
	Size           ButtonSize
	Toggled        bool
	Disabled       bool
	NoSelectedFill bool
	// Busy swaps the glyph for the spinner inside the same box and blocks
	// activation, as Button's Busy does.
	Busy bool
	// IconFilled fills the glyph's closed outline, so IconSquare reads as the
	// solid stop square.
	IconFilled bool
	// Round draws the box as a circle instead of the radius.md square.
	Round bool
	// FocusWash shows keyboard focus as the variant's hover wash instead of
	// the §3.4 outer focus ring, for the app chrome buttons that sit on
	// AppBg around the islands (Left Rail, Right Stripe, Top Bar, Status
	// Bar — ui-kit §3.4, FUG-109): many of them rest against the window
	// edge, where an outer ring would lose its far segment to the surface.
	// The wash fades in and out with the ring's Snappy motion and, when the
	// button is toggled, stacks over the selected fill so a focused toggled
	// button stays distinct from a merely toggled one.
	FocusWash bool
}

// IconButtonState is the long-lived state the caller keeps per logical
// control (UK-02).
type IconButtonState struct {
	pressable
	spin Spinner
}

// NewIconButtonState builds the state for one icon button.
func NewIconButtonState() *IconButtonState { return &IconButtonState{pressable: newPressable()} }

// Measure returns the box: the square of the size token, at least
// size.hit.min (§6.3). It draws nothing and touches no input source.
func (s *IconButtonState) Measure(_ *Env, gtx *layout.Context, p *IconButtonProps) layout.Dimensions {
	side := max(controlHeight(gtx, p.Size), gtx.Dp(theme.HitMin))
	return layout.Dimensions{Size: image.Pt(side, side)}
}

// errIconButtonName reports the missing accessible name of §6.3.
var errIconButtonName = errors.New("an IconButton needs a Label: it is the accessible name and the tooltip text")

// Layout draws the control at the current offset and reports whether it was
// activated this frame (UK-06), with Button's keyboard behavior. An empty
// Label or an unknown icon is a programming error and comes back as an
// error.
func (s *IconButtonState) Layout(env *Env, gtx *layout.Context, p *IconButtonProps) (bool, error) {
	if p.Label == "" {
		return false, errIconButtonName
	}
	side := s.Measure(env, gtx, p).Size
	clicked, mv := s.begin(env, gtx, side, pressOpts{disabled: p.Disabled, toggled: p.Toggled, busy: p.Busy})
	look := iconButtonLookOf(env, p.Variant, p.Toggled, p.Disabled)
	radius := gtx.Dp(theme.RadiusMD)
	if p.Round || p.Variant == IconButtonPrimaryRound {
		radius = side.Y / 2
	}
	if p.NoSelectedFill {
		look.sel.A = 0
	}
	var err error
	content := func(fg color.NRGBA) {
		d := buttonIconSize(p.Size)
		box := gtx.Dp(d)
		origin := image.Pt((side.X-box)/2, (side.Y-box)/2)
		if p.Busy && !p.Disabled {
			at(gtx, origin, func(gtx *layout.Context) { s.spin.Layout(env, gtx, box, fg) })
			return
		}
		if p.IconFilled {
			fillGlyphBox(gtx, origin, box, fg)
		}
		err = drawIconAt(env, gtx, origin, p.Icon, d, fg)
	}
	if p.FocusWash {
		s.paintFocusWash(env, gtx, image.Rectangle{Max: side}, radius, look, mv, content)
	} else {
		s.paint(env, gtx, image.Rectangle{Max: side}, radius, look, mv, content)
	}
	if err != nil {
		return false, fmt.Errorf("draw the icon button: %w", err)
	}
	if !p.Disabled && env.Preview == (Preview{}) {
		env.TooltipAnchor(
			s.Tag(),
			image.Rectangle{Max: side},
			s.click.Hovered(),
			env.FocusVisible(gtx, s.Tag()),
			false,
			image.Point{},
			TooltipProps{Text: p.Label, Shortcut: p.Shortcut},
		)
	}
	return clicked, nil
}

// iconButtonLookOf resolves the color pairing of one IconButton (UK-03):
// ghost rests on IconMuted over nothing and lifts to Fg under interaction
// or when toggled, so the glyph keeps 4.5:1 over its wash on every chrome
// surface (UK-E04); secondary and bordered read Fg. The toggled state sits
// on SelectedWash, independent of hover (§6.3). Disabled draws the whole
// look at DisabledOpacity (§4.1).
func iconButtonLookOf(env *Env, v IconButtonVariant, toggled, disabled bool) controlLook {
	c := env.Th.Chrome()
	l := controlLook{hover: c.HoverWash, press: c.PressedWash, sel: c.SelectedWash, selFocus: c.SelectedFocusWash, fg: c.IconMuted, fgHover: c.Fg, ripple: c.RippleWash, ring: c.FocusBorder}
	switch v {
	case IconButtonGhost:
		// Ghost rests on the bare surface in the colors set above.
	case IconButtonSecondary:
		l.base, l.hover, l.fg = c.FillSoft, c.FillSoftHover, c.Fg
	case IconButtonBordered:
		l.border, l.hover, l.press, l.fg = c.BorderSubtle, c.FillSoft, c.FillSoftHover, c.Fg
	case IconButtonPrimaryRound:
		l.base, l.hover, l.press, l.fg, l.fgHover, l.ripple = c.Action, c.ActionHover, c.ActionPressed, c.ActionFg, c.ActionFg, c.RippleOnAction
		l.ring = c.Action
	}
	if toggled {
		l.fg = c.Fg
	}
	if disabled {
		l = l.dim(theme.DisabledOpacity)
	}
	return l
}

// fillGlyphBox fills the rounded square a 24-grid glyph such as IconSquare
// outlines, so the stroke and the fill read as one solid shape.
func fillGlyphBox(gtx *layout.Context, origin image.Point, box int, c color.NRGBA) {
	inset := box * 3 / 24
	r := image.Rect(origin.X+inset, origin.Y+inset, origin.X+box-inset, origin.Y+box-inset)
	fillLayer(gtx, r, box*2/24, c, 1)
}

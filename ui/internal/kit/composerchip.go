package kit

import (
	"errors"
	"fmt"
	"image"
	"image/color"

	"gioui.org/io/event"
	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/op/clip"
	"gioui.org/unit"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// ComposerChip, desktop-app §5 / FUG-121: compact pill control in the row
// beneath the composer input (model picker, reasoning effort, workspace root,
// workspace). Interactive chips open a menu or popover and reflect Active
// selection state; ReadOnly chips display a fixed session's profile without
// click activation while still surfacing their Tooltip on hover.
//
// Props and state are separate (UK-02): callers rebuild ComposerChipProps each
// frame and keep one ComposerChipState per logical chip.

// ComposerChipProps are the per-frame, caller-owned properties of a chip.
//
// Prefix and Suffix are the muted parts around Label ("fsap ›" before the
// root, "· high" after the model). When the chip is narrower than its content
// only Label shrinks, ending in an ellipsis; Tooltip carries the full text.
type ComposerChipProps struct {
	Icon         IconName
	Prefix       string
	Label        string
	Suffix       string
	TrailingIcon IconName
	Active       bool
	Disabled     bool
	ReadOnly     bool
	// Warning draws the label and icon in the warning status color, for a chip
	// whose value needs a second look (an auto-approving mode).
	Warning         bool
	Tooltip         string
	AccessibleLabel string
}

// ComposerChipState is the long-lived state for one ComposerChip (UK-02).
type ComposerChipState struct {
	press     pressable
	roTag     struct{}
	roHovered bool
}

// NewComposerChipState builds the state for one ComposerChip.
func NewComposerChipState() *ComposerChipState {
	return &ComposerChipState{press: newPressable()}
}

// Tag returns the chip's input tag for focus scripting and previews.
func (s *ComposerChipState) Tag() event.Tag { return s.press.Tag() }

var errComposerChipEmptyLabel = errors.New("kit.ComposerChip: Label or AccessibleLabel is required")

type chipBoxSpec struct {
	w, h     int
	padX     int
	gap      int
	leadPx   int
	trailPx  int
	prefixW  int
	textMaxW int
	suffixW  int
}

func chipGapsWidth(gap, leadPx, trailPx, bodyParts, bodyW int) int {
	extra := 0
	if bodyParts > 1 {
		extra += (bodyParts - 1) * gap
	}
	if leadPx > 0 && bodyW > 0 {
		extra += gap
	}
	if trailPx > 0 && (bodyW > 0 || leadPx > 0) {
		extra += gap
	}
	return extra
}

func iconDim(gtx *layout.Context, name IconName, size unit.Dp) int {
	if name == "" {
		return 0
	}
	return gtx.Dp(size)
}

func computeChipBox(env *Env, gtx *layout.Context, p *ComposerChipProps) chipBoxSpec {
	padX := gtx.Dp(theme.SpaceMD)
	gap := gtx.Dp(theme.SpaceXS)
	h := max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	leadPx := iconDim(gtx, p.Icon, theme.IconSM)
	trailPx := iconDim(gtx, p.TrailingIcon, theme.IconXS)
	prefixW, suffixW := 0, 0
	if p.Prefix != "" {
		prefixW = measureLabel(env, gtx, theme.TypeSmall(), p.Prefix).X
	}
	if p.Suffix != "" {
		suffixW = measureLabel(env, gtx, theme.TypeSmall(), p.Suffix).X
	}
	labelW := 0
	if p.Label != "" {
		labelW = measureLabel(env, gtx, theme.TypeSmall(), p.Label).X
	}
	parts := 0
	for _, w := range []int{prefixW, labelW, suffixW} {
		if w > 0 {
			parts++
		}
	}
	body := prefixW + labelW + suffixW
	fixed := 2*padX + leadPx + trailPx + chipGapsWidth(gap, leadPx, trailPx, parts, body) + prefixW + suffixW
	w := max(labelW+fixed, gtx.Dp(theme.HitMin))
	textMaxW := labelW
	if gtx.Constraints.Max.X > 0 && gtx.Constraints.Max.X < 1<<20 && w > gtx.Constraints.Max.X {
		w = max(gtx.Constraints.Max.X, gtx.Dp(theme.HitMin))
		textMaxW = max(w-fixed, 0)
	}
	return chipBoxSpec{
		w: w, h: h, padX: padX, gap: gap,
		leadPx: leadPx, trailPx: trailPx,
		prefixW: prefixW, textMaxW: textMaxW, suffixW: suffixW,
	}
}

// Measure returns the chip's box without drawing or touching the input source.
func (s *ComposerChipState) Measure(env *Env, gtx *layout.Context, p *ComposerChipProps) layout.Dimensions {
	spec := computeChipBox(env, gtx, p)
	return layout.Dimensions{
		Size:     image.Pt(spec.w, spec.h),
		Baseline: (spec.h + labelLine(env, gtx, theme.TypeSmall())) / 2,
	}
}

// Layout draws the chip at the current offset and reports whether it was
// clicked this frame (UK-06). ReadOnly and Disabled chips never report clicks.
func (s *ComposerChipState) Layout(env *Env, gtx *layout.Context, p *ComposerChipProps) (bool, error) {
	if p.Label == "" && p.AccessibleLabel == "" && p.Prefix == "" {
		return false, errComposerChipEmptyLabel
	}
	spec := computeChipBox(env, gtx, p)
	box := image.Pt(spec.w, spec.h)
	r := image.Rectangle{Max: box}
	radius := box.Y / 2

	if p.ReadOnly {
		return false, s.layoutReadOnly(env, gtx, r, radius, spec, p)
	}
	s.roHovered = false
	clicked, mv := s.press.begin(env, gtx, box, pressOpts{disabled: p.Disabled, toggled: p.Active})
	look := chipLook(env, p.Disabled, false)
	var drawErr error
	s.press.paint(env, gtx, r, radius, look, mv, func(fg color.NRGBA) {
		iconCol := mix(env.Th.Chrome().IconMuted, fg, max(unit01(mv.hover), unit01(mv.press)))
		if p.Warning {
			fg = env.Th.Status().Warning
			iconCol = fg
		}
		if p.Disabled {
			iconCol = fade(env.Th.Chrome().IconMuted, theme.DisabledOpacity)
		}
		drawErr = s.drawContent(env, gtx, spec, p, fg, iconCol)
	})
	if drawErr != nil {
		return false, fmt.Errorf("draw the composer chip: %w", drawErr)
	}
	if !p.Disabled && p.Tooltip != "" && env.Preview == (Preview{}) {
		env.TooltipAnchor(
			s.press.Tag(), r,
			s.press.click.Hovered(), env.FocusVisible(gtx, s.press.Tag()),
			false, image.Point{}, TooltipProps{Text: p.Tooltip},
		)
	}
	return clicked, nil
}

func (s *ComposerChipState) layoutReadOnly(env *Env, gtx *layout.Context, r image.Rectangle, radius int, spec chipBoxSpec, p *ComposerChipProps) error {
	if !p.Disabled {
		s.trackReadOnlyHover(gtx, r)
	} else {
		s.roHovered = false
	}
	look := chipLook(env, p.Disabled, true)
	fillLayer(gtx, r, radius, look.base, 1)
	if look.border.A != 0 {
		strokeRRect(gtx.Ops, r, radius, float32(gtx.Dp(theme.Hairline)), look.border)
	}
	iconCol := env.Th.Chrome().IconMuted
	fg := look.fg
	if p.Warning {
		fg = env.Th.Status().Warning
		iconCol = fg
	}
	if p.Disabled {
		iconCol = fade(iconCol, theme.DisabledOpacity)
	}
	if err := s.drawContent(env, gtx, spec, p, fg, iconCol); err != nil {
		return fmt.Errorf("draw the read-only composer chip: %w", err)
	}
	if !p.Disabled && p.Tooltip != "" && env.Preview == (Preview{}) {
		env.TooltipAnchor(&s.roTag, r, s.roHovered, false, false, image.Point{}, TooltipProps{Text: p.Tooltip})
	}
	return nil
}

func (s *ComposerChipState) trackReadOnlyHover(gtx *layout.Context, r image.Rectangle) {
	area := clip.Rect(r).Push(gtx.Ops)
	event.Op(gtx.Ops, &s.roTag)
	area.Pop()
	for {
		ev, ok := gtx.Event(pointer.Filter{Target: &s.roTag, Kinds: pointer.Enter | pointer.Leave | pointer.Cancel})
		if !ok {
			return
		}
		if pe, is := ev.(pointer.Event); is {
			switch pe.Kind {
			case pointer.Enter:
				s.roHovered = true
			case pointer.Leave, pointer.Cancel:
				s.roHovered = false
			case pointer.Press, pointer.Release, pointer.Move, pointer.Drag, pointer.Scroll:
			}
		}
	}
}

func (s *ComposerChipState) drawContent(env *Env, gtx *layout.Context, spec chipBoxSpec, p *ComposerChipProps, fg, iconCol color.NRGBA) error {
	soft := env.Th.Chrome().FgMuted
	if p.ReadOnly {
		soft = env.Th.Chrome().FgSubtle
	}
	if p.Disabled {
		soft = fade(soft, theme.DisabledOpacity)
	}
	x := spec.padX
	if p.Icon != "" {
		y := (spec.h - spec.leadPx) / 2
		if err := drawIconAt(env, gtx, image.Pt(x, y), p.Icon, theme.IconSM, iconCol); err != nil {
			return err
		}
		x += spec.leadPx + spec.gap
	}
	lineH := labelLine(env, gtx, theme.TypeSmall())
	y := (spec.h - lineH) / 2
	if p.Prefix != "" {
		drawRunAt(env, gtx, image.Pt(x, y), spec.prefixW, lineH, theme.TypeSmall(), soft, p.Prefix, false)
		x += spec.prefixW + spec.gap
	}
	if p.Label != "" && spec.textMaxW > 0 {
		drawEllipsisRunAt(env, gtx, image.Pt(x, y), spec.textMaxW, lineH, fg, p.Label)
		x += spec.textMaxW + spec.gap
	}
	if p.Suffix != "" {
		drawRunAt(env, gtx, image.Pt(x, y), spec.suffixW, lineH, theme.TypeSmall(), soft, p.Suffix, false)
		x += spec.suffixW + spec.gap
	}
	if p.TrailingIcon != "" {
		ty := (spec.h - spec.trailPx) / 2
		if err := drawIconAt(env, gtx, image.Pt(x, ty), p.TrailingIcon, theme.IconXS, iconCol); err != nil {
			return err
		}
	}
	return nil
}

func chipLook(env *Env, disabled, readOnly bool) controlLook {
	c := env.Th.Chrome()
	l := controlLook{
		base:    c.FillSoft,
		hover:   c.FillSoftHover,
		press:   c.PressedWash,
		sel:     c.SelectedWash,
		border:  c.BorderSubtle,
		ring:    c.FocusBorder,
		fg:      c.Fg,
		fgHover: c.Fg,
		ripple:  c.RippleWash,
	}
	if readOnly {
		// A fixed chip is a label, not a control: outline only, no fill.
		l.base.A = 0
		l.fg = c.FgMuted
		l.fgHover = c.FgMuted
	}
	if disabled {
		l = l.dim(theme.DisabledOpacity)
	}
	return l
}

// drawEllipsisRunAt draws the chip label on one line inside maxW, ending in an
// ellipsis when cut, and records its run bounds.
func drawEllipsisRunAt(env *Env, gtx *layout.Context, pt image.Point, maxW, h int, col color.NRGBA, txt string) {
	at(gtx, pt, func(gtx *layout.Context) {
		g := *gtx
		g.Constraints = layout.Constraints{Max: image.Pt(maxW, h)}
		dims := drawTextEllipsis(env, &g, theme.TypeSmall(), col, txt)
		recordRun(env, image.Rectangle{Max: dims.Size}.Add(pt))
	})
}

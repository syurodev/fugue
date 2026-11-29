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
type ComposerChipProps struct {
	Icon            IconName
	Label           string
	TrailingIcon    IconName
	Active          bool
	Disabled        bool
	ReadOnly        bool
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
	textMaxW int
}

func chipGapsWidth(gap, leadPx, trailPx, labelW int) int {
	extra := 0
	if leadPx > 0 && labelW > 0 {
		extra += gap
	}
	if trailPx > 0 && (labelW > 0 || leadPx > 0) {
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
	single := measureLabel(env, gtx, theme.TypeSmall(), p.Label)
	fixed := 2*padX + leadPx + trailPx + chipGapsWidth(gap, leadPx, trailPx, single.X)
	w := max(single.X+fixed, gtx.Dp(theme.HitMin))
	textMaxW := single.X
	if gtx.Constraints.Max.X > 0 && gtx.Constraints.Max.X < 1<<20 && w > gtx.Constraints.Max.X {
		w = max(gtx.Constraints.Max.X, gtx.Dp(theme.HitMin))
		textMaxW = max(w-fixed, 0)
	}
	return chipBoxSpec{
		w: w, h: h, padX: padX, gap: gap,
		leadPx: leadPx, trailPx: trailPx, textMaxW: textMaxW,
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
	if p.Label == "" && p.AccessibleLabel == "" {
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
	if p.Disabled {
		iconCol = fade(iconCol, theme.DisabledOpacity)
	}
	if err := s.drawContent(env, gtx, spec, p, look.fg, iconCol); err != nil {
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
	x := spec.padX
	if p.Icon != "" {
		y := (spec.h - spec.leadPx) / 2
		if err := drawIconAt(env, gtx, image.Pt(x, y), p.Icon, theme.IconSM, iconCol); err != nil {
			return err
		}
		x += spec.leadPx
		if p.Label != "" {
			x += spec.gap
		}
	}
	if p.Label != "" && spec.textMaxW > 0 {
		lineH := labelLine(env, gtx, theme.TypeSmall())
		y := (spec.h - lineH) / 2
		drawRunAt(env, gtx, image.Pt(x, y), spec.textMaxW, lineH, theme.TypeSmall(), fg, p.Label, true)
		x += spec.textMaxW
		if p.TrailingIcon != "" {
			x += spec.gap
		}
	}
	if p.TrailingIcon != "" {
		y := (spec.h - spec.trailPx) / 2
		if err := drawIconAt(env, gtx, image.Pt(x, y), p.TrailingIcon, theme.IconXS, iconCol); err != nil {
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
		l.fg = c.FgMuted
		l.fgHover = c.FgMuted
	}
	if disabled {
		l = l.dim(theme.DisabledOpacity)
	}
	return l
}

// ComposerChipItem pairs one chip's state and properties for ComposerChipRow.
type ComposerChipItem struct {
	State *ComposerChipState
	Props ComposerChipProps
}

// ComposerChipRow lays out a horizontal row of ComposerChips separated by
// theme.SpaceXS, returning the index of the clicked chip or -1 if none.
func ComposerChipRow(env *Env, gtx *layout.Context, items []ComposerChipItem) (int, error) {
	if len(items) == 0 {
		return -1, nil
	}
	clickedIdx := -1
	var firstErr error
	children := make([]layout.FlexChild, 0, len(items)*2)
	for i := range items {
		idx := i
		item := &items[idx]
		if idx > 0 {
			children = append(children, layout.Rigid(layout.Spacer{Width: unit.Dp(theme.SpaceXS)}.Layout))
		}
		children = append(children, layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			clicked, err := item.State.Layout(env, &local, &item.Props)
			if err != nil && firstErr == nil {
				firstErr = err
			}
			if clicked && clickedIdx < 0 {
				clickedIdx = idx
			}
			return item.State.Measure(env, &local, &item.Props)
		}))
	}
	layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(*gtx, children...)
	return clickedIdx, firstErr
}

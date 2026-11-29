package appwin

import (
	"image"
	"strings"

	"gioui.org/io/key"
	"gioui.org/layout"
	"gioui.org/op/clip"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

func (c *composer) draftOverlayOpen() bool {
	d := c.draft
	return d.active && (d.modelPop.IsOpen() || d.effortMenu.IsOpen() || d.rootMenu.IsOpen() || d.wsMenu.IsOpen())
}

// layoutDraftPane renders the empty draft transcript area above the draft
// composer and chip row.
func (c *composer) layoutDraftPane(env *kit.Env, gtx *layout.Context, sc *screens, connected bool) {
	paint.FillShape(gtx.Ops, env.Th.Chrome().CanvasBg, clip.Rect{Max: gtx.Constraints.Max}.Op())
	w, h := gtx.Constraints.Max.X, gtx.Constraints.Max.Y
	measure := *gtx
	measure.Constraints.Min = image.Pt(w, 0)
	measure.Constraints.Max.X = w
	rowH := c.measureDraft(env, &measure)
	pane := image.Pt(w, max(h-rowH, 0))
	env.Offset(gtx, image.Pt(0, pane.Y), func(gtx *layout.Context) {
		local := *gtx
		local.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
		c.layoutDraftComposer(env, &local, sc, connected)
	})
}

func (c *composer) measureDraft(env *kit.Env, gtx *layout.Context) int {
	d := c.draft
	area := d.area.Measure(env, gtx, &kit.TextAreaProps{
		MaxLines: composerMaxLines, EnterSubmits: true,
	}).Size.Y
	sendH := d.send.Measure(env, gtx, kit.ButtonProps{
		Text: sendLabelText, Variant: kit.Primary, Size: kit.SizeLG,
	}).Size.Y
	row := max(area, sendH)
	row += gtx.Dp(theme.SpaceXS) + max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	if d.lastErr != "" {
		tone := env.Th.Status().Danger
		if d.refused {
			tone = env.Th.Status().Warning
		}
		errH := measureLabel(env, gtx, theme.TypeSmall(), tone, d.lastErr, gtx.Constraints.Max.X).Y
		row += errH + gtx.Dp(theme.SpaceXS)
	}
	return row
}

func (c *composer) layoutDraftComposer(env *kit.Env, gtx *layout.Context, sc *screens, connected bool) layout.Dimensions {
	d := c.draft
	if d.focusWanted {
		d.focusWanted = false
		gtx.Execute(key.FocusCmd{Tag: d.area.Tag()})
	}
	disabled := !connected || d.starting
	dims := layout.Flex{Axis: layout.Vertical}.Layout(*gtx,
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return c.layoutDraftErr(env, &gtx)
		}),
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return c.layoutDraftInput(env, &gtx, sc, disabled)
		}),
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return c.layoutDraftChipRow(env, &gtx, sc, disabled)
		}),
	)
	c.layoutDraftOverlays(env, gtx, sc)
	return dims
}

func (c *composer) layoutDraftErr(env *kit.Env, gtx *layout.Context) layout.Dimensions {
	d := c.draft
	if d.lastErr == "" {
		return layout.Dimensions{}
	}
	return layout.Inset{Bottom: theme.SpaceXS}.Layout(*gtx, func(gtx layout.Context) layout.Dimensions {
		tone := env.Th.Status().Danger
		if d.refused {
			tone = env.Th.Status().Warning
		}
		l := gtx
		l.Constraints.Min.X = gtx.Constraints.Max.X
		dims := kit.Paragraph(env, &l, theme.TypeSmall(), tone, d.lastErr)
		return layout.Dimensions{Size: dims.Size}
	})
}

func (c *composer) layoutDraftInput(env *kit.Env, gtx *layout.Context, sc *screens, disabled bool) layout.Dimensions {
	d := c.draft
	return layout.Flex{Axis: layout.Horizontal, Alignment: layout.End}.Layout(*gtx,
		layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
			local := gtx
			helper := ""
			if d.starting {
				helper = "starting…"
			}
			props := &kit.TextAreaProps{
				Placeholder:  "Ask anything to start a session…",
				MaxLines:     composerMaxLines,
				EnterSubmits: true,
				Disabled:     disabled,
				Helper:       helper,
			}
			ev := d.area.Layout(env, &local, props)
			if ev.Submitted {
				c.submitDraft(sc)
			}
			d.area.ScrollToCaret()
			return d.area.Measure(env, &local, props)
		}),
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			local := gtx
			return layout.Inset{Left: theme.SpaceSM}.Layout(local, func(gtx layout.Context) layout.Dimensions {
				l := gtx
				canSend := !disabled && strings.TrimSpace(d.area.Text()) != ""
				props := kit.ButtonProps{
					Text: sendLabelText, Variant: kit.Primary, Size: kit.SizeLG,
					Disabled: !canSend, Busy: d.starting,
				}
				clicked, err := d.send.Layout(env, &l, props)
				if err != nil {
					sc.fail(err)
				}
				if clicked {
					c.submitDraft(sc)
				}
				return d.send.Measure(env, &l, props)
			})
		}),
	)
}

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
	return d.active && (d.modelMenu.IsOpen() || d.modelPop.IsOpen() || d.placeMenu.IsOpen() || d.modeMenu.IsOpen())
}

// layoutDraftPane renders the empty draft transcript area above the centered,
// rounded bordered draft composer card and chip row.
func (c *composer) layoutDraftPane(env *kit.Env, gtx *layout.Context, sc *screens, connected bool) {
	paint.FillShape(gtx.Ops, env.Th.Chrome().CanvasBg, clip.Rect{Max: gtx.Constraints.Max}.Op())
	w, h := gtx.Constraints.Max.X, gtx.Constraints.Max.Y
	measure := *gtx
	measure.Constraints.Min = image.Pt(w, 0)
	measure.Constraints.Max.X = w
	rowH := c.measureDraft(env, &measure, sc)
	pane := image.Pt(w, max(h-rowH, 0))
	env.Offset(gtx, image.Pt(0, pane.Y), func(gtx *layout.Context) {
		local := *gtx
		local.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
		c.layoutDraftComposer(env, &local, sc, connected)
	})
}

type draftMetrics struct {
	cardW      int
	innerW     int
	errH       int
	areaH      int
	chipH      int
	toolbarH   int
	pad        int
	gap        int
	total      int
	attachH    int
	chipOrigin image.Point
	// input is the text area's box in the draft pane, where the slash menu
	// anchors.
	input image.Rectangle
}

func (c *composer) computeDraftMetrics(env *kit.Env, gtx *layout.Context, sc *screens) draftMetrics {
	d := c.draft
	cardW := teamChatWidth(gtx)
	pad := gtx.Dp(theme.SpaceLG)
	gap := gtx.Dp(theme.SpaceSM)
	innerW := max(cardW-2*pad, 0)

	innerCtx := *gtx
	innerCtx.Constraints = layout.Constraints{Min: image.Pt(innerW, 0), Max: image.Pt(innerW, gtx.Constraints.Max.Y)}
	helper := c.draftHelper(sc)
	areaH := d.area.Measure(env, &innerCtx, &kit.TextAreaProps{
		MaxLines: composerMaxLines, EnterSubmits: true, Helper: helper, Borderless: true,
	}).Size.Y
	sendSize := d.send.Measure(env, &innerCtx, arrowButtonProps(tipSend, false, false)).Size
	chipH := max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	toolbarH := max(chipH, sendSize.Y)
	attachH := attachRowHeight(gtx, d.attach)
	plusW := d.attach.plus.Measure(env, &innerCtx, attachButtonProps(false)).Size.X + gap

	errH := 0
	if d.lastErr != "" {
		tone := env.Th.Status().Danger
		if d.refused {
			tone = env.Th.Status().Warning
		}
		errH = measureLabel(env, gtx, theme.TypeSmall(), tone, d.lastErr, cardW).Y + gap
	}
	cardX := max(0, (gtx.Constraints.Max.X-cardW)/2)
	chipY := errH + pad + attachH + areaH + gap + max(0, toolbarH-chipH)/2
	return draftMetrics{
		cardW:      cardW,
		innerW:     innerW,
		errH:       errH,
		areaH:      areaH,
		chipH:      chipH,
		toolbarH:   toolbarH,
		pad:        pad,
		gap:        gap,
		total:      errH + 2*pad + attachH + areaH + gap + toolbarH + pad,
		attachH:    attachH,
		chipOrigin: image.Pt(cardX+pad+plusW, chipY),
		input:      image.Rect(cardX+pad, errH+pad+attachH, cardX+pad+innerW, errH+pad+attachH+areaH),
	}
}

func (c *composer) measureDraft(env *kit.Env, gtx *layout.Context, sc *screens) int {
	return c.computeDraftMetrics(env, gtx, sc).total
}

func (c *composer) layoutDraftComposer(env *kit.Env, gtx *layout.Context, sc *screens, connected bool) {
	d := c.draft
	if d.focusWanted {
		d.focusWanted = false
		gtx.Execute(key.FocusCmd{Tag: d.area.Tag()})
	}
	disabled := !connected || d.starting
	m := c.computeDraftMetrics(env, gtx, sc)
	draft := d.area.Text()
	pm := c.draftPromptMenu(sc, draft, disabled)
	var chosen string
	var ateReturn bool
	if pm == nil {
		d.slash.Close()
		pm = &promptMenu{}
	} else {
		chosen, ateReturn = syncSlashMenu(gtx, d.area, d.slash, d.slashSynced, draft, pm.items)
	}
	mentionBackspace(gtx, d.area, &d.mentionTokens)

	layoutTeamChatWidth(gtx, env, theme.SpaceLG, func(g layout.Context) layout.Dimensions {
		return layout.Flex{Axis: layout.Vertical}.Layout(g,
			layout.Rigid(func(gtx layout.Context) layout.Dimensions {
				return c.layoutDraftErr(env, &gtx)
			}),
			layout.Rigid(func(gtx layout.Context) layout.Dimensions {
				return layoutLeadComposerSurface(gtx, env, d.area, func(gtx layout.Context) layout.Dimensions {
					return layout.Flex{Axis: layout.Vertical}.Layout(gtx,
						layout.Rigid(func(gtx layout.Context) layout.Dimensions {
							return c.layoutAttachRow(env, &gtx, sc, d.attach, d.vendor)
						}),
						layout.Rigid(func(gtx layout.Context) layout.Dimensions {
							return c.layoutDraftInputArea(env, &gtx, sc, disabled, ateReturn)
						}),
						spacerH(theme.SpaceSM),
						layout.Rigid(func(gtx layout.Context) layout.Dimensions {
							return c.layoutDraftToolbar(env, &gtx, sc, disabled)
						}),
					)
				})
			}),
		)
	})
	d.slashSynced = layoutSlashMenu(env, gtx, sc, &slashMenuView{
		area: d.area, menu: d.slash, draft: draft, query: pm.query, chosen: chosen, items: pm.items, anchor: m.input,
		loading: pm.loading, empty: pm.empty, noRes: pm.noRes, apply: pm.apply,
	})
	c.layoutDraftOverlays(env, gtx, sc, m.chipOrigin)
}

func (c *composer) layoutDraftErr(env *kit.Env, gtx *layout.Context) layout.Dimensions {
	d := c.draft
	if d.lastErr == "" {
		return layout.Dimensions{}
	}
	return layout.Inset{Bottom: theme.SpaceSM}.Layout(*gtx, func(gtx layout.Context) layout.Dimensions {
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

func (c *composer) layoutDraftInputArea(env *kit.Env, gtx *layout.Context, sc *screens, disabled, ateReturn bool) layout.Dimensions {
	d := c.draft
	local := *gtx
	helper := c.draftHelper(sc)
	props := &kit.TextAreaProps{
		Placeholder:  "Ask anything to start a session…",
		MaxLines:     composerMaxLines,
		EnterSubmits: true,
		Disabled:     disabled,
		Helper:       helper,
		Borderless:   true,
	}
	ev := d.area.Layout(env, &local, props)
	if ev.FocusLost {
		d.slash.Close()
	}
	if ev.Submitted && !ateReturn {
		c.submitDraft(sc)
	}
	d.area.ScrollToCaret()
	return d.area.Measure(env, &local, props)
}

func (c *composer) layoutDraftToolbar(env *kit.Env, gtx *layout.Context, sc *screens, disabled bool) layout.Dimensions {
	d := c.draft
	canSend := !disabled && strings.TrimSpace(d.area.Text()) != "" &&
		c.attachBlockReason(d.vendor, d.attach.items) == ""
	var props *kit.IconButtonProps
	if d.starting {
		props = arrowButtonProps(tipStarting, false, true)
	} else {
		props = arrowButtonProps(tipSend, !canSend, false)
	}
	return layout.Flex{Axis: layout.Horizontal, Alignment: layout.Middle}.Layout(*gtx,
		layout.Rigid(func(gtx layout.Context) layout.Dimensions {
			return layout.Inset{Right: theme.SpaceSM}.Layout(gtx, func(gtx layout.Context) layout.Dimensions {
				return c.layoutAttachButton(env, &gtx, sc, d.attach, attachDraftTag, disabled)
			})
		}),
		layout.Flexed(1, func(gtx layout.Context) layout.Dimensions {
			local := gtx
			return c.layoutDraftChipRow(env, &local, sc, disabled)
		}),
		layoutRoundButton(env, sc, d.send, props, func() { c.submitDraft(sc) }),
	)
}

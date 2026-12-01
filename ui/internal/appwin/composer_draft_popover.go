package appwin

import (
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

const labelEffort = "Effort"

func (c *composer) layoutDraftOverlays(env *kit.Env, gtx *layout.Context, sc *screens, chipOrigin image.Point) {
	d := c.draft
	if !d.active {
		return
	}
	c.tickModels(env, sc)
	env.Offset(gtx, chipOrigin, func(gtx *layout.Context) {
		c.layoutModelMenu(env, gtx, sc)
		c.layoutModelPopover(env, gtx, sc)
		c.layoutPlaceMenu(env, gtx, sc)
		c.layoutDraftModeMenu(env, gtx, sc)
	})
}

func (c *composer) layoutModelPopover(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	_, err := d.modelPop.Layout(env, gtx, &kit.PopoverProps{
		Anchor:      d.modelAnchor,
		Title:       "Custom model",
		Width:       c.modelPopoverWidth(gtx),
		FocusOnOpen: d.modelField.Tag(),
		Measure:     func(mg *layout.Context) image.Point { return c.measureModelPopover(env, mg) },
		Content:     func(cg *layout.Context) { c.layoutModelPopoverContent(env, cg, sc) },
	})
	if err != nil {
		sc.fail(err)
	}
}

// modelPopoverWidth is wide enough for the six effort segments on one row.
func (c *composer) modelPopoverWidth(gtx *layout.Context) int {
	return gtx.Dp(theme.SidebarWidth + 3*theme.SpaceXXL + 2*theme.SpaceXL)
}

func (c *composer) effortSegmentedProps() kit.SegmentedProps {
	return kit.SegmentedProps{Options: effortSegments(), Selected: effortIndex(c.draft.effort)}
}

func (c *composer) measureModelPopover(env *kit.Env, gtx *layout.Context) image.Point {
	d := c.draft
	rowH := gtx.Dp(theme.Row)
	gap := gtx.Dp(theme.SpaceSM)
	lineH := gtx.Sp(theme.TypeSmall().Line)

	y := lineH + gtx.Dp(theme.SpaceXS)
	y += len(knownVendors()) * rowH
	y += gap
	y += d.modelField.Measure(env, gtx, c.modelTextFieldProps()).Size.Y
	return image.Pt(gtx.Constraints.Max.X, y)
}

func (c *composer) modelTextFieldProps() *kit.TextFieldProps {
	return &kit.TextFieldProps{
		Label:       "Model",
		Placeholder: labelVendorDefault,
		Helper:      "Empty uses the vendor default.",
	}
}

func (c *composer) layoutModelPopoverContent(env *kit.Env, gtx *layout.Context, sc *screens) {
	gap := gtx.Dp(theme.SpaceSM)
	w := gtx.Constraints.Max.X
	y := c.layoutPopoverVendorSection(env, gtx, sc, w, 0) + gap
	c.layoutPopoverModelField(env, gtx, sc, w, y)
}

// layoutPopoverEffortRow draws the effort label and its segmented control at
// y and returns the height used below y.
func (c *composer) layoutPopoverEffortRow(env *kit.Env, gtx *layout.Context, sc *screens, y int) int {
	d := c.draft
	lineH := gtx.Sp(theme.TypeSmall().Line)
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		kit.Label(env, g, theme.TypeSmall(), env.Th.Chrome().FgSubtle, labelEffort)
	})
	segY := y + lineH + gtx.Dp(theme.SpaceXS)
	props := c.effortSegmentedProps()
	var segH int
	env.Offset(gtx, image.Pt(0, segY), func(g *layout.Context) {
		changed, next, err := d.effortSeg.Layout(env, g, props)
		if err != nil {
			sc.fail(err)
		}
		if changed {
			d.effort = effortLevels()[next].id
			d.touched = true
		}
		segH = d.effortSeg.Measure(env, g, props).Size.Y
	})
	return segY + segH - y
}

func (c *composer) layoutPopoverVendorSection(env *kit.Env, gtx *layout.Context, sc *screens, w, y int) int {
	d := c.draft
	rowH := gtx.Dp(theme.Row)
	lineH := gtx.Sp(theme.TypeSmall().Line)
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		kit.Label(env, g, theme.TypeSmall(), env.Th.Chrome().FgSubtle, "Vendor")
	})
	y += lineH + gtx.Dp(theme.SpaceXS)

	for _, v := range knownVendors() {
		vendor := v
		reason := c.vendorDisabledReason(sc, vendor)
		row := d.vendorRows[vendor]
		env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
			lg := *g
			lg.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
			_, ev := row.Layout(env, &lg, &kit.ListRowProps{
				Icon:      vendorIcon(vendor),
				Label:     vendorDisplayName(vendor),
				Secondary: reason,
				Selected:  d.vendor == vendor,
				Disabled:  reason != "",
			})
			if ev.Clicked && reason == "" {
				c.chooseDraftVendor(sc, vendor)
			}
		})
		y += rowH
	}
	return y
}

func (c *composer) layoutPopoverModelField(env *kit.Env, gtx *layout.Context, sc *screens, w, y int) int {
	d := c.draft
	tfProps := c.modelTextFieldProps()
	tfH := d.modelField.Measure(env, gtx, tfProps).Size.Y
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		lg := *g
		lg.Constraints.Min.X = w
		lg.Constraints.Max.X = w
		ev, err := d.modelField.Layout(env, &lg, tfProps)
		if err != nil {
			sc.fail(err)
		}
		if ev.Changed {
			d.model = d.modelField.Text()
			d.touched = true
		}
		if ev.Submitted {
			d.touched = true
			d.model = strings.TrimSpace(d.modelField.Text())
			d.modelPop.Close()
		}
	})
	return tfH
}

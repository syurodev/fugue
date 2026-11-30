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
	env.Offset(gtx, chipOrigin, func(gtx *layout.Context) {
		c.layoutModelPopover(env, gtx, sc)
		c.layoutPlaceMenu(env, gtx, sc)
	})
}

func (c *composer) layoutModelPopover(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	// Wide enough for the six effort segments on one row.
	popW := gtx.Dp(theme.SidebarWidth + 3*theme.SpaceXXL + 2*theme.SpaceXL)
	recent := c.recentModels(sc, d.wsID, d.vendor)
	_, err := d.modelPop.Layout(env, gtx, &kit.PopoverProps{
		Anchor:      d.modelAnchor,
		Title:       "Model & effort",
		Width:       popW,
		FocusOnOpen: d.modelField.Tag(),
		Measure: func(mg *layout.Context) image.Point {
			return c.measureModelPopover(env, mg, recent)
		},
		Content: func(cg *layout.Context) {
			c.layoutModelPopoverContent(env, cg, sc, recent)
		},
	})
	if err != nil {
		sc.fail(err)
	}
}

func (c *composer) effortSegmentedProps() kit.SegmentedProps {
	return kit.SegmentedProps{Options: effortSegments(), Selected: effortIndex(c.draft.effort)}
}

func (c *composer) measureModelPopover(env *kit.Env, gtx *layout.Context, recent []string) image.Point {
	d := c.draft
	rowH := gtx.Dp(theme.Row)
	gap := gtx.Dp(theme.SpaceSM)
	lineH := gtx.Sp(theme.TypeSmall().Line)

	y := lineH + gtx.Dp(theme.SpaceXS)
	y += len(knownVendors()) * rowH
	y += gap
	y += d.modelField.Measure(env, gtx, c.modelTextFieldProps()).Size.Y
	if c.draftShowsEffort() {
		y += gap + lineH + gtx.Dp(theme.SpaceXS)
		y += d.effortSeg.Measure(env, gtx, c.effortSegmentedProps()).Size.Y
	}
	if len(recent) > 0 {
		y += gap + lineH + gtx.Dp(theme.SpaceXS)
		y += len(recent) * rowH
	}
	return image.Pt(gtx.Constraints.Max.X, y)
}

func (c *composer) modelTextFieldProps() *kit.TextFieldProps {
	return &kit.TextFieldProps{
		Label:       "Model",
		Placeholder: labelVendorDefault,
		Helper:      "Empty uses the vendor default.",
	}
}

func (c *composer) layoutModelPopoverContent(env *kit.Env, gtx *layout.Context, sc *screens, recent []string) {
	d := c.draft
	gap := gtx.Dp(theme.SpaceSM)
	w := gtx.Constraints.Max.X
	y := c.layoutPopoverVendorSection(env, gtx, sc, w, 0) + gap
	y += c.layoutPopoverModelField(env, gtx, sc, w, y)
	if c.draftShowsEffort() {
		y += gap + c.layoutPopoverEffortRow(env, gtx, sc, y+gap)
	}
	if len(recent) > 0 {
		c.layoutPopoverRecentSection(env, gtx, d, recent, w, y+gap)
	}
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
				Icon:      kit.IconCPU,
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

func (c *composer) layoutPopoverRecentSection(env *kit.Env, gtx *layout.Context, d *draftSession, recent []string, w, y int) {
	rowH := gtx.Dp(theme.Row)
	lineH := gtx.Sp(theme.TypeSmall().Line)
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		kit.Label(env, g, theme.TypeSmall(), env.Th.Chrome().FgSubtle, "Recent in workspace")
	})
	y += lineH + gtx.Dp(theme.SpaceXS)
	for i, m := range recent {
		modelName := m
		row := d.recentRows[i]
		env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
			lg := *g
			lg.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
			_, ev := row.Layout(env, &lg, &kit.ListRowProps{
				Label:    modelName,
				Selected: d.model == modelName,
			})
			if ev.Clicked {
				d.model = modelName
				d.touched = true
				d.modelField.SetText(modelName)
				d.modelPop.Close()
			}
		})
		y += rowH
	}
}

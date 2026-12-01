package appwin

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// layoutModelMenu draws the model chip's menu (FUG-125) over the groups the
// vendors' lists and the draft make, with the effort row of FUG-121 under the
// list when the vendor has effort levels.
func (c *composer) layoutModelMenu(env *kit.Env, gtx *layout.Context, sc *screens) {
	d := c.draft
	if d.modelTab == "" {
		d.modelTab = d.vendor
	}
	vendors := knownVendors()
	tabs := make([]kit.GroupedMenuTab, 0, len(vendors))
	for _, v := range vendors {
		tabs = append(tabs, kit.GroupedMenuTab{ID: v, Label: vendorDisplayName(v), Icon: vendorIcon(v)})
	}
	props := &kit.GroupedMenuProps{
		Anchor:      d.modelAnchor,
		Title:       "Model",
		Width:       c.modelPopoverWidth(gtx),
		Placeholder: labelModelSearch,
		Tabs:        tabs,
		ActiveTab:   d.modelTab,
		OnTab:       func(id string) { d.modelTab = id },
		Groups:      c.modelMenuGroups(sc),
		MoreLabel:   labelMoreModels,
		EmptyLabel:  labelNoModelMatch,
	}
	if c.draftShowsEffort() {
		props.FooterMeasure = func(mg *layout.Context) image.Point { return c.measureEffortRow(env, mg) }
		props.FooterContent = func(cg *layout.Context) { c.layoutPopoverEffortRow(env, cg, sc, 0) }
	}
	res, err := d.modelMenu.Layout(env, gtx, props)
	if err != nil {
		sc.fail(err)
	}
	if res.Chosen != "" {
		c.chooseModelItem(sc, res.Chosen)
	}
}

func (c *composer) measureEffortRow(env *kit.Env, gtx *layout.Context) image.Point {
	lineH := gtx.Sp(theme.TypeSmall().Line)
	seg := c.draft.effortSeg.Measure(env, gtx, c.effortSegmentedProps()).Size.Y
	return image.Pt(gtx.Constraints.Max.X, lineH+gtx.Dp(theme.SpaceXS)+seg)
}

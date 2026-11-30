package main

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

// The GroupedMenu page (UK-09, FUG-125): inline specimens of the searchable,
// grouped pick list — at rest with a check, a "More models" row, a disabled
// group and a refreshing group, and with a search typed across the groups.
// The specimens re-open if a stray click closed them, so the matrix is stable.

const (
	gmCustomID = "custom"
	gmRest     = "rest"
	gmSearch   = "searching"
)

func groupedMenuStates() []string { return []string{gmRest, gmSearch} }

type groupedMenuPage struct {
	specimens [2]*kit.GroupedMenuState
}

func newGroupedMenuPage() groupedMenuPage {
	var gp groupedMenuPage
	for i := range gp.specimens {
		gp.specimens[i] = kit.NewGroupedMenuState()
		gp.specimens[i].Open()
	}
	gp.specimens[1].SetQuery("max")
	return gp
}

func groupedMenuGroups() []kit.GroupedMenuGroup {
	items := func(prefix string, n int) []kit.GroupedMenuItem {
		out := []kit.GroupedMenuItem{{ID: prefix + "-default", Label: "Default", Search: "default"}}
		for i := 1; i < n; i++ {
			id := prefix + "-" + string(rune('a'+i))
			out = append(out, kit.GroupedMenuItem{ID: id, Label: "Model " + string(rune('A'+i)), Search: id})
		}
		return out
	}
	one := items("one", 10)
	one[2].Checked = true
	one[3].Label = "Model D (max effort)"
	two := items("two", 3)
	two[1].Label = "Model B (max effort)"
	return []kit.GroupedMenuGroup{
		{ID: "one", Title: "Vendor one", Icon: kit.IconCPU, Items: one, Busy: true, BusyLabel: "Refreshing…"},
		{ID: "two", Title: "Vendor two", Icon: kit.IconCPU, Items: two},
		{ID: "three", Title: "Vendor three", Icon: kit.IconCPU, Note: "Signed out"},
		{ID: gmCustomID, Pinned: true, Items: []kit.GroupedMenuItem{{ID: gmCustomID, Label: "Custom model…", Search: gmCustomID}}},
	}
}

func (p *pages) layoutGroupedMenus(gtx *layout.Context) {
	p.base = p.origin
	y := p.paragraph(gtx, gtx.Constraints.Max.X, "GroupedMenu: a Popover with a Search TextField, groups of rows under their headers, a check on the chosen row, a More row that opens the group's overflow as a Menu submenu, a disabled group with its reason and a spinner row while a group refreshes. The query matches label and id, case-insensitively, across groups.") + gtx.Dp(theme.SpaceXL)
	p.flow(gtx, y, []block{func(gtx *layout.Context, dry bool) image.Point {
		row := make([]cellDraw, 0, 2)
		for i, st := range groupedMenuStates() {
			row = append(row, p.groupedMenuCell(gtx, i, st))
		}
		return p.matrix(gtx, "specimens", groupedMenuStates(), [][]cellDraw{row}, dry)
	}})
}

func (p *pages) groupedMenuCell(gtx *layout.Context, i int, st string) cellDraw {
	gm := p.gm.specimens[i]
	props := &kit.GroupedMenuProps{
		Title: "Model", Width: 320, Placeholder: "Search models", MoreLabel: "More models",
		EmptyLabel: "No matching model", Groups: groupedMenuGroups(), Inline: true,
	}
	return cellDraw{
		col: i, key: cell{compGroupedMenu, 0, 0, st}, tag: gm,
		box: measure(gtx, func(gtx *layout.Context) image.Point {
			res, err := gm.Layout(p.env, gtx, props)
			if err != nil {
				p.err = err
			}
			return res.Size
		}),
		lay: func(gtx *layout.Context) {
			if _, err := gm.Layout(p.env, gtx, props); err != nil {
				p.err = err
			}
			if !gm.IsOpen() {
				gm.Open()
				if st == gmSearch {
					gm.SetQuery("max")
				}
			}
		},
	}
}

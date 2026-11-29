package main

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	labelKind     = "Kind"
	labelAll      = "All"
	labelFact     = "fact"
	labelDecision = "decision"
	labelUnver    = "unverified"
)

type filterBarPage struct {
	bars     [2]*kit.FilterBarState
	kindSel  string
	stateSel string
}

func newFilterBarPage() filterBarPage {
	b1 := kit.NewFilterBarState()
	b1.SetQuery("auth")
	return filterBarPage{
		bars:     [2]*kit.FilterBarState{kit.NewFilterBarState(), b1},
		kindSel:  labelFact,
		stateSel: labelUnver,
	}
}

func (p *pages) layoutFilterBars(gtx *layout.Context) {
	p.base = p.origin
	y := p.paragraph(gtx, gtx.Constraints.Max.X, "FilterBar: full-width search TextField + Filters Popover with vertical Select filters and Clear filters action, debouncing search input via Env.Now.") + gtx.Dp(theme.SpaceXL)
	p.flow(gtx, y, []block{p.filterBarSpecBlock})
}

func (p *pages) filterBarPropsList() []struct {
	label string
	props kit.FilterBarProps
	state *kit.FilterBarState
} {
	kindOpts := []kit.SelectOption{{ID: "", Label: labelAll}, {ID: labelFact, Label: "Fact"}, {ID: labelDecision, Label: "Decision"}}
	verOpts := []kit.SelectOption{{ID: "", Label: labelAll}, {ID: labelUnver, Label: "Unverified"}}
	return []struct {
		label string
		props kit.FilterBarProps
		state *kit.FilterBarState
	}{
		{
			label: "default (empty)",
			state: p.fb.bars[0],
			props: kit.FilterBarProps{
				SearchPlaceholder: "Search entries…",
				Filters: []kit.FilterSelect{
					{ID: "kind", Placeholder: labelKind, Options: kindOpts},
					{ID: "verified", Placeholder: "Status", Options: verOpts},
				},
			},
		},
		{
			label: "active filters",
			state: p.fb.bars[1],
			props: kit.FilterBarProps{
				SearchPlaceholder: "Search entries…",
				Filters: []kit.FilterSelect{
					{ID: "kind", Placeholder: labelKind, Selected: p.fb.kindSel, Options: kindOpts},
					{ID: "verified", Placeholder: "Status", Selected: p.fb.stateSel, Options: verOpts},
				},
			},
		},
	}
}

func (p *pages) filterBarSpecBlock(gtx *layout.Context, dry bool) image.Point {
	c := p.env.Th.Chrome()
	line := gtx.Sp(theme.TypeSmall().Line)
	gap := gtx.Dp(theme.SpaceLG)
	w := min(gtx.Constraints.Max.X, gtx.Dp(theme.MainSlotMinWidth))

	y := line + gap
	for i, sp := range p.filterBarPropsList() {
		if !dry {
			p.caption(gtx, image.Pt(0, y), sp.label, c.FgSubtle)
		}
		y += line + gtx.Dp(theme.SpaceXS)
		sz := p.placeFilterBarSample(gtx, dry, i, w, y, sp.state, sp.props)
		y += sz.Y + gap
	}
	if !dry {
		p.caption(gtx, image.Point{}, "FilterBar", c.FgMuted)
	}
	return image.Pt(w, y)
}

func (p *pages) placeFilterBarSample(gtx *layout.Context, dry bool, idx, w, y int, st *kit.FilterBarState, props kit.FilterBarProps) image.Point {
	g := *gtx
	g.Constraints.Max.X = w
	sz := st.Measure(p.env, &g, props)
	if dry {
		return sz
	}
	cd := cellDraw{
		key: cell{compFilterBar, idx, 0, stRest},
		box: sz,
		lay: func(gtx *layout.Context) {
			lg := *gtx
			lg.Constraints.Max.X = w
			_, res, err := st.Layout(p.env, &lg, props)
			if err != nil && p.err == nil {
				p.err = err
			}
			if idx == 1 && res.Changed {
				p.fb.kindSel = res.State.Selected["kind"]
				p.fb.stateSel = res.State.Selected["verified"]
			}
		},
	}
	p.place(gtx, image.Pt(0, y), &cd)
	return sz
}

package main

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

type composerChipPage struct {
	chips [5]*kit.ComposerChipState
}

func newComposerChipPage() composerChipPage {
	var p composerChipPage
	for i := range p.chips {
		p.chips[i] = kit.NewComposerChipState()
	}
	return p
}

func (p *pages) layoutComposerChips(gtx *layout.Context) {
	p.base = p.origin
	y := p.paragraph(gtx, gtx.Constraints.Max.X, "ComposerChip: compact pill control under the composer input for model, effort, root, and workspace; interactive before start, read-only with tooltip after start.") + gtx.Dp(theme.SpaceXL)
	p.flow(gtx, y, []block{p.composerChipSpecBlock})
}

func (p *pages) composerChipSpecs() []struct {
	label string
	props kit.ComposerChipProps
} {
	return []struct {
		label string
		props kit.ComposerChipProps
	}{
		{
			label: "interactive (model)",
			props: kit.ComposerChipProps{
				Icon:         kit.IconCPU,
				Label:        "Claude: sonnet",
				TrailingIcon: kit.IconChevronsUpDown,
			},
		},
		{
			label: "active (open)",
			props: kit.ComposerChipProps{
				Icon:         kit.IconCPU,
				Label:        "Claude: opus",
				TrailingIcon: kit.IconChevronsUpDown,
				Active:       true,
			},
		},
		{
			label: "effort",
			props: kit.ComposerChipProps{
				Label:        "Effort: high",
				TrailingIcon: kit.IconChevronsUpDown,
			},
		},
		{
			label: "disabled",
			props: kit.ComposerChipProps{
				Icon:         kit.IconFolder,
				Label:        "main",
				TrailingIcon: kit.IconChevronsUpDown,
				Disabled:     true,
			},
		},
		{
			label: "read-only (after start)",
			props: kit.ComposerChipProps{
				Icon:     kit.IconCPU,
				Label:    "Claude: sonnet",
				ReadOnly: true,
				Tooltip:  "Fixed for this session — start a new session to change it",
			},
		},
	}
}

func (p *pages) composerChipSpecBlock(gtx *layout.Context, dry bool) image.Point {
	c := p.env.Th.Chrome()
	line := gtx.Sp(theme.TypeSmall().Line)
	gap := gtx.Dp(theme.SpaceLG)
	w := min(gtx.Constraints.Max.X, gtx.Dp(theme.MainSlotMinWidth))

	y := line + gap
	for i := range p.composerChipSpecs() {
		sp := p.composerChipSpecs()[i]
		st := p.cc.chips[i]
		sz := measure(gtx, func(gtx *layout.Context) image.Point {
			return st.Measure(p.env, gtx, &sp.props).Size
		})
		if !dry {
			p.caption(gtx, image.Pt(0, y), sp.label, c.FgSubtle)
		}
		y += line + gtx.Dp(theme.SpaceXS)
		if !dry {
			idx := i
			pr := sp.props
			cd := cellDraw{
				key: cell{compComposerChip, idx, 0, stRest},
				tag: st.Tag(),
				box: sz,
				lay: func(gtx *layout.Context) {
					if _, err := st.Layout(p.env, gtx, &pr); err != nil && p.err == nil {
						p.err = err
					}
				},
			}
			p.place(gtx, image.Pt(0, y), &cd)
		}
		y += sz.Y + gap
	}
	if !dry {
		p.caption(gtx, image.Point{}, "ComposerChip", c.FgMuted)
	}
	return image.Pt(w, y)
}

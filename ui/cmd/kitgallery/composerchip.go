package main

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/kit"
	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	chipModelDemo  = "claude-sonnet-4-5"
	chipEffortDemo = "· high"
)

type composerChipPage struct {
	chips [5]*kit.ComposerChipState
	rows  [2]*kit.ComposerChipRowState
	items [2][]kit.ComposerChipItem
}

func newComposerChipPage() composerChipPage {
	var p composerChipPage
	for i := range p.chips {
		p.chips[i] = kit.NewComposerChipState()
	}
	for i := range p.rows {
		p.rows[i] = kit.NewComposerChipRowState()
		p.items[i] = []kit.ComposerChipItem{
			{State: kit.NewComposerChipState(), Shrink: true, Props: kit.ComposerChipProps{
				Icon: kit.IconCPU, Label: chipModelDemo, Suffix: chipEffortDemo, TrailingIcon: kit.IconChevronsUpDown,
			}},
			{State: kit.NewComposerChipState(), Props: kit.ComposerChipProps{
				Icon: kit.IconAppWindow, Prefix: "fsap ›", Label: "api", TrailingIcon: kit.IconChevronsUpDown,
			}},
		}
	}
	return p
}

func (p *pages) layoutComposerChips(gtx *layout.Context) {
	p.base = p.origin
	y := p.paragraph(gtx, gtx.Constraints.Max.X, "ComposerChip: compact pill control under the composer input for model, effort, root, and workspace; interactive before start, read-only with tooltip after start.") + gtx.Dp(theme.SpaceXL)
	p.flow(gtx, y, []block{p.composerChipSpecBlock, p.composerChipRowBlock})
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
			label: "interactive (model · effort)",
			props: kit.ComposerChipProps{
				Icon:         kit.IconCPU,
				Label:        chipModelDemo,
				Suffix:       chipEffortDemo,
				TrailingIcon: kit.IconChevronsUpDown,
			},
		},
		{
			label: "active (open)",
			props: kit.ComposerChipProps{
				Icon:         kit.IconCPU,
				Label:        "claude-opus-4-1",
				Suffix:       "· max",
				TrailingIcon: kit.IconChevronsUpDown,
				Active:       true,
			},
		},
		{
			label: "workspace › root",
			props: kit.ComposerChipProps{
				Icon:         kit.IconAppWindow,
				Prefix:       "fsap ›",
				Label:        "api",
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
				Label:    chipModelDemo,
				Suffix:   chipEffortDemo,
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

// composerChipRowBlock shows the one-line row at two widths: shrunk to fit,
// then clipped under the fade with the scroll button.
func (p *pages) composerChipRowBlock(gtx *layout.Context, dry bool) image.Point {
	c := p.env.Th.Chrome()
	line := gtx.Sp(theme.TypeSmall().Line)
	gap := gtx.Dp(theme.SpaceLG)
	chipH := max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
	widths := [2]int{gtx.Dp(300), gtx.Dp(210)}
	labels := [2]string{"row: model label shrinks first", "row: clipped, fade and scroll button"}
	y := 0
	for i := range widths {
		if !dry {
			p.caption(gtx, image.Pt(0, y), labels[i], c.FgSubtle)
		}
		y += line + gtx.Dp(theme.SpaceXS)
		if !dry {
			at(gtx, image.Pt(0, y), func(gtx *layout.Context) {
				g := *gtx
				g.Constraints.Max.X = widths[i]
				props := &kit.ComposerChipRowProps{Items: p.cc.items[i], FadeTo: c.CanvasBg}
				if _, err := p.cc.rows[i].Layout(p.env, &g, props); err != nil && p.err == nil {
					p.err = err
				}
			})
		}
		y += chipH + gap
	}
	return image.Pt(max(widths[0], widths[1]), y)
}

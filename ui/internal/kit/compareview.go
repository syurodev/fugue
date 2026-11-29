package kit

import (
	"image"
	"image/color"

	"gioui.org/layout"
	"gioui.org/op"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// CompareView exists so any two-state inspection (such as import conflict diffs,
// setting overrides, or revision comparisons) renders aligned field rows side
// by side on the slot surface separated by hairlines, with changed fields washed
// and tagged while long values wrap rather than reimplementing comparison
// tables per screen (UK-02, UK-03).
//
//	dims, err := cmpView.Layout(env, gtx, kit.CompareViewProps{
//	    LeftTitle:  "On this machine",
//	    RightTitle: "In the file",
//	    Rows:       rows,
//	})

// CompareRow describes one aligned field in a CompareView.
type CompareRow struct {
	Name    string
	Left    string
	Right   string
	Changed bool
}

// CompareViewProps configures a CompareView for one frame (UK-02).
type CompareViewProps struct {
	LeftTitle  string
	RightTitle string
	Rows       []CompareRow
}

// CompareViewState holds per-row TagStates for changed badges (UK-02).
type CompareViewState struct {
	tags []*TagState
}

// NewCompareViewState builds a CompareViewState.
func NewCompareViewState() *CompareViewState {
	return &CompareViewState{}
}

func (s *CompareViewState) tagFor(i int) *TagState {
	for len(s.tags) <= i {
		s.tags = append(s.tags, NewTagState())
	}
	return s.tags[i]
}

// Layout draws the two-column comparison rows on the surface separated by
// Divider hairlines and returns its dimensions.
func (s *CompareViewState) Layout(env *Env, gtx *layout.Context, p CompareViewProps) (layout.Dimensions, error) {
	w := gtx.Constraints.Max.X
	if w <= 0 {
		return layout.Dimensions{}, nil
	}
	rowPad := gtx.Dp(theme.SpaceSM)
	innerW := max(w-2*rowPad, 0)

	var firstErr error
	noteErr := func(err error) {
		if err != nil && firstErr == nil {
			firstErr = err
		}
	}

	y := s.drawHeader(env, gtx, innerW, rowPad, p)
	y += gtx.Dp(theme.SpaceXS)
	y += drawCompareDivider(env, gtx, w, y)

	for i := range p.Rows {
		if i > 0 {
			y += gtx.Dp(theme.SpaceXS)
			y += drawCompareDivider(env, gtx, w, y)
			y += gtx.Dp(theme.SpaceXS)
		} else {
			y += gtx.Dp(theme.SpaceXS)
		}
		h := s.drawRow(env, gtx, w, rowPad, y, i, &p.Rows[i], noteErr)
		y += h
	}

	return layout.Dimensions{Size: image.Pt(w, y)}, firstErr
}

func drawCompareDivider(env *Env, gtx *layout.Context, w, y int) int {
	at(gtx, image.Pt(0, y), func(g *layout.Context) {
		dg := *g
		dg.Constraints = layout.Constraints{Max: image.Pt(w, g.Constraints.Max.Y)}
		Divider(env, &dg, DividerProps{})
	})
	return max(gtx.Dp(theme.Hairline), 1)
}

func (s *CompareViewState) drawHeader(env *Env, gtx *layout.Context, innerW, padX int, p CompareViewProps) int {
	colGap := gtx.Dp(theme.SpaceMD)
	colW := max((innerW-colGap)/2, 0)
	leftTitle := p.LeftTitle
	if leftTitle == "" {
		leftTitle = "Left"
	}
	rightTitle := p.RightTitle
	if rightTitle == "" {
		rightTitle = "Right"
	}
	c := env.Th.Chrome()
	var lh, rh int
	at(gtx, image.Pt(padX, 0), func(g *layout.Context) {
		lg := *g
		lg.Constraints = layout.Constraints{Max: image.Pt(colW, g.Constraints.Max.Y)}
		lh = Paragraph(env, &lg, theme.TypeLabel(), c.Fg, leftTitle).Size.Y
	})
	at(gtx, image.Pt(padX+colW+colGap, 0), func(g *layout.Context) {
		rg := *g
		rg.Constraints = layout.Constraints{Max: image.Pt(colW, g.Constraints.Max.Y)}
		rh = Paragraph(env, &rg, theme.TypeLabel(), c.Fg, rightTitle).Size.Y
	})
	return max(lh, rh)
}

func (s *CompareViewState) drawRow(env *Env, gtx *layout.Context, w, rowPad, topY, idx int, row *CompareRow, noteErr func(error)) int {
	colInnerW := max(w-2*rowPad, 0)
	colGap := gtx.Dp(theme.SpaceMD)
	colW := max((colInnerW-colGap)/2, 0)
	warnTone := env.Th.StatusTone(theme.StatusWarning)

	rec := op.Record(gtx.Ops)
	ry := rowPad + s.drawRowHeader(env, gtx, rowPad, topY+rowPad, colInnerW, idx, row, noteErr)
	colsH := s.drawRowCols(env, gtx, rowPad, topY+ry, colW, colGap, row)
	ry += colsH + rowPad
	rowCall := rec.Stop()

	if row.Changed {
		rowRect := image.Rect(0, topY, w, topY+ry)
		fillLayer(gtx, rowRect, gtx.Dp(theme.RadiusMD), warnTone.Fill, 1)
	}
	rowCall.Add(gtx.Ops)
	return ry
}

func (s *CompareViewState) drawRowHeader(env *Env, gtx *layout.Context, leftX, topY, colInnerW, idx int, row *CompareRow, noteErr func(error)) int {
	if row.Name == "" && !row.Changed {
		return 0
	}
	headH := 0
	nameMaxW := colInnerW
	if row.Changed {
		tag := s.tagFor(idx)
		tagProps := TagProps{Variant: TagStatus, Status: theme.StatusWarning, Text: "changed"}
		mg := *gtx
		mg.Constraints = layout.Constraints{Max: image.Pt(colInnerW, gtx.Constraints.Max.Y)}
		tagDims, err := tag.Measure(env, &mg, tagProps)
		noteErr(err)
		tagX := max(leftX+colInnerW-tagDims.Size.X, leftX)
		nameMaxW = max(colInnerW-tagDims.Size.X-gtx.Dp(theme.SpaceSM), 0)
		at(gtx, image.Pt(tagX, topY), func(g *layout.Context) {
			tg := *g
			tg.Constraints = layout.Constraints{Max: tagDims.Size}
			_, lErr := tag.Layout(env, &tg, tagProps)
			noteErr(lErr)
		})
		headH = max(headH, tagDims.Size.Y)
	}
	if row.Name != "" && nameMaxW > 0 {
		at(gtx, image.Pt(leftX, topY), func(g *layout.Context) {
			ng := *g
			ng.Constraints = layout.Constraints{Max: image.Pt(nameMaxW, g.Constraints.Max.Y)}
			d := Paragraph(env, &ng, theme.TypeSmall(), env.Th.Chrome().FgMuted, row.Name)
			headH = max(headH, d.Size.Y)
		})
	}
	return headH + gtx.Dp(theme.SpaceXS)
}

func (s *CompareViewState) drawRowCols(env *Env, gtx *layout.Context, leftX, topY, colW, colGap int, row *CompareRow) int {
	c := env.Th.Chrome()
	leftText, leftColor := compareCellText(row.Left, c.Fg, c.FgSubtle)
	rightText, rightColor := compareCellText(row.Right, c.Fg, c.FgSubtle)
	var lh, rh int
	at(gtx, image.Pt(leftX, topY), func(g *layout.Context) {
		lg := *g
		lg.Constraints = layout.Constraints{Max: image.Pt(colW, g.Constraints.Max.Y)}
		lh = Paragraph(env, &lg, theme.TypeBody(), leftColor, leftText).Size.Y
	})
	at(gtx, image.Pt(leftX+colW+colGap, topY), func(g *layout.Context) {
		rg := *g
		rg.Constraints = layout.Constraints{Max: image.Pt(colW, g.Constraints.Max.Y)}
		rh = Paragraph(env, &rg, theme.TypeBody(), rightColor, rightText).Size.Y
	})
	colsH := max(lh, rh)
	if colsH > 0 {
		at(gtx, image.Pt(leftX+colW+colGap/2, topY), func(g *layout.Context) {
			dg := *g
			dg.Constraints = layout.Constraints{Max: image.Pt(max(gtx.Dp(theme.Hairline), 1), colsH)}
			Divider(env, &dg, DividerProps{Orientation: Vertical})
		})
	}
	return colsH
}

func compareCellText(val string, fg, subtle color.NRGBA) (string, color.NRGBA) {
	if val == "" {
		return "—", subtle
	}
	return val, fg
}

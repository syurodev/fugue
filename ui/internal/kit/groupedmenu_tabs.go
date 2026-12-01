package kit

import (
	"image"
	"image/color"

	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/op/clip"
	"gioui.org/op/paint"
	"gioui.org/widget"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// GroupedMenuTab is one switcher pill above the grouped list (e.g. a vendor
// tab in the model picker) that filters the list to the matching group when
// the search query is empty.
type GroupedMenuTab struct {
	ID       string
	Label    string
	Icon     IconName
	Disabled bool
}

func (s *GroupedMenuState) tabClick(id string) *widget.Clickable {
	if s.tabClicks == nil {
		s.tabClicks = map[string]*widget.Clickable{}
	}
	c, ok := s.tabClicks[id]
	if !ok {
		c = &widget.Clickable{}
		s.tabClicks[id] = c
	}
	return c
}

func (s *GroupedMenuState) showTabs(p *GroupedMenuProps) bool {
	return len(p.Tabs) > 0 && s.Query() == ""
}

func (s *GroupedMenuState) tabBarHeight(gtx *layout.Context) int {
	return max(gtx.Dp(theme.ControlXS), gtx.Dp(theme.HitMin))
}

func (s *GroupedMenuState) layoutTabs(env *Env, gtx *layout.Context, p *GroupedMenuProps, w int) error {
	h := s.tabBarHeight(gtx)
	gap := gtx.Dp(theme.SpaceXS)
	n := len(p.Tabs)
	tabW := max((w-gap*(n-1))/max(n, 1), 1)
	var firstErr error
	x := 0
	for i := range p.Tabs {
		tab := &p.Tabs[i]
		cw := tabW
		if i == n-1 {
			cw = max(w-x, 1)
		}
		env.Offset(gtx, image.Pt(x, 0), func(g *layout.Context) {
			if err := s.layoutTabItem(env, g, p, tab, image.Pt(cw, h)); err != nil && firstErr == nil {
				firstErr = err
			}
		})
		x += cw + gap
	}
	return firstErr
}

func (s *GroupedMenuState) layoutTabItem(env *Env, gtx *layout.Context, p *GroupedMenuProps, tab *GroupedMenuTab, size image.Point) error {
	c := env.Th.Chrome()
	cl := s.tabClick(tab.ID)
	if cl.Clicked(*gtx) && !tab.Disabled && p.OnTab != nil {
		s.scroll.SetOffset(0)
		p.OnTab(tab.ID)
	}
	active := p.ActiveTab == tab.ID
	rad := gtx.Dp(theme.RadiusMD)
	box := image.Rectangle{Max: size}
	if active {
		fillRRect(gtx.Ops, box, rad, c.SelectedWash)
		strokeRRect(gtx.Ops, box, rad, float32(max(gtx.Dp(theme.Hairline), 1)), c.BorderSubtle)
	} else if cl.Hovered() && !tab.Disabled {
		fillRRect(gtx.Ops, box, rad, c.HoverWash)
	}
	fg := c.FgMuted
	iconColor := c.IconMuted
	if active {
		fg = c.Fg
		iconColor = c.Fg
	}
	if tab.Disabled {
		fg = fade(c.FgMuted, theme.DisabledOpacity)
		iconColor = fade(c.IconMuted, theme.DisabledOpacity)
	}
	if err := drawTabContent(env, gtx, tab, size, iconColor, fg); err != nil {
		return err
	}
	if !tab.Disabled {
		defer clip.Rect(box).Push(gtx.Ops).Pop()
		pointer.CursorPointer.Add(gtx.Ops)
		cl.Layout(*gtx, func(_ layout.Context) layout.Dimensions { return layout.Dimensions{Size: size} })
	}
	return nil
}

func drawTabContent(env *Env, gtx *layout.Context, tab *GroupedMenuTab, size image.Point, iconColor, fg color.NRGBA) error {
	gap := gtx.Dp(theme.SpaceXS)
	iconPx := 0
	if tab.Icon != "" {
		iconPx = gtx.Dp(theme.IconSM)
	}
	lblSize := measureLabel(env, gtx, theme.TypeSmall(), tab.Label)
	totalW := lblSize.X
	if iconPx > 0 {
		totalW += iconPx + gap
	}
	x := max((size.X-totalW)/2, gtx.Dp(theme.SpaceXS))
	if iconPx > 0 {
		if err := drawIconAt(env, gtx, image.Pt(x, (size.Y-iconPx)/2), tab.Icon, theme.IconSM, iconColor); err != nil {
			return err
		}
		x += iconPx + gap
	}
	at(gtx, image.Pt(x, centerLabelY(env, gtx, theme.TypeSmall(), size.Y)), func(g *layout.Context) {
		g.Constraints.Max.X = max(size.X-x-gtx.Dp(theme.SpaceXS), 0)
		Label(env, g, theme.TypeSmall(), fg, tab.Label)
	})
	return nil
}

func drawFooterDivider(env *Env, gtx *layout.Context, y, w int) {
	h := max(gtx.Dp(theme.Hairline), 1)
	r := image.Rect(0, y, w, y+h)
	paint.FillShape(gtx.Ops, env.Th.Chrome().BorderSubtle, clip.Rect(r).Op())
}

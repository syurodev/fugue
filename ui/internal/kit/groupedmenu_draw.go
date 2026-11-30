package kit

import (
	"image"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// The GroupedMenu rows and the overflow submenu (groupedmenu.go).

// drawEntries draws every row at its place in the scrolled content and
// returns the chosen row's ID.
func (s *GroupedMenuState) drawEntries(env *Env, gtx *layout.Context, p *GroupedMenuProps, es []gmEntry, w int) (string, error) {
	var chosen string
	var firstErr error
	rowH := gtx.Dp(theme.Row)
	y := 0
	for i := range es {
		e := &es[i]
		h := gmEntryHeight(env, gtx, e, i == 0)
		id, err := s.drawEntry(env, gtx, p, e, image.Pt(0, y), image.Pt(w, h), rowH)
		if err != nil && firstErr == nil {
			firstErr = err
		}
		if id != "" {
			chosen = id
		}
		y += h
	}
	return chosen, firstErr
}

// drawEntry draws one entry in the box at top of the given size.
func (s *GroupedMenuState) drawEntry(env *Env, gtx *layout.Context, p *GroupedMenuProps, e *gmEntry, top, size image.Point, rowH int) (string, error) {
	switch e.kind {
	case gmHeader:
		return "", s.drawHeader(env, gtx, e, top, size)
	case gmBusy:
		s.drawBusy(env, gtx, e, top, rowH)
		return "", nil
	case gmItem, gmNote, gmMore:
		return s.drawRow(env, gtx, p, e, top, size.X, rowH)
	}
	return "", nil
}

func (s *GroupedMenuState) drawRow(env *Env, gtx *layout.Context, p *GroupedMenuProps, e *gmEntry, top image.Point, w, rowH int) (string, error) {
	props := gmRowProps(p, e)
	var ev ListRowEvents
	at(gtx, top, func(g *layout.Context) {
		lg := *g
		lg.Constraints = layout.Constraints{Min: image.Pt(w, rowH), Max: image.Pt(w, rowH)}
		_, ev = s.rowState(e.key).Layout(env, &lg, &props)
	})
	if e.kind == gmMore {
		s.moreRects[e.key] = image.Rectangle{Min: top, Max: top.Add(image.Pt(w, rowH))}
	}
	if (!ev.Clicked && !ev.Opened) || props.Disabled {
		return "", ev.Err
	}
	switch e.kind {
	case gmMore:
		s.moreKey = e.key
		s.more.Open()
	case gmItem:
		return e.item.ID, ev.Err
	case gmHeader, gmNote, gmBusy:
	}
	return "", ev.Err
}

func gmRowProps(p *GroupedMenuProps, e *gmEntry) ListRowProps {
	switch e.kind {
	case gmNote:
		return ListRowProps{Label: e.title, Disabled: true}
	case gmMore:
		return ListRowProps{Label: p.MoreLabel, TrailingIcon: IconChevronRight}
	case gmHeader, gmItem, gmBusy:
	}
	props := ListRowProps{Label: e.item.Label, Secondary: e.item.Secondary, Disabled: e.item.Disabled}
	if e.item.Checked {
		props.TrailingIcon = IconCheck
	}
	return props
}

func (s *GroupedMenuState) drawHeader(env *Env, gtx *layout.Context, e *gmEntry, top, size image.Point) error {
	c := env.Th.Chrome()
	padX := gtx.Dp(theme.SpaceMD)
	line := labelLine(env, gtx, theme.TypeSmall())
	x := padX
	y := top.Y + size.Y - line - gtx.Dp(theme.SpaceXXS)
	if e.icon != "" {
		px := gtx.Dp(theme.IconSM)
		if err := drawIconAt(env, gtx, image.Pt(x, y+(line-px)/2), e.icon, theme.IconSM, c.IconMuted); err != nil {
			return err
		}
		x += px + gtx.Dp(theme.SpaceSM)
	}
	at(gtx, image.Pt(x, y), func(g *layout.Context) {
		g.Constraints.Max.X = max(size.X-x-padX, 0)
		Label(env, g, theme.TypeSmall(), c.FgSubtle, e.title)
	})
	return nil
}

func (s *GroupedMenuState) drawBusy(env *Env, gtx *layout.Context, e *gmEntry, top image.Point, rowH int) {
	c := env.Th.Chrome()
	d := gtx.Dp(theme.IconSM)
	x := gtx.Dp(theme.SpaceMD)
	at(gtx, image.Pt(x, top.Y+(rowH-d)/2), func(g *layout.Context) { s.spin.Layout(env, g, d, c.IconMuted) })
	at(gtx, image.Pt(x+d+gtx.Dp(theme.SpaceSM), top.Y+centerLabelY(env, gtx, theme.TypeBody(), rowH)), func(g *layout.Context) {
		Label(env, g, theme.TypeBody(), c.FgMuted, e.title)
	})
}

// layoutMore runs the overflow submenu of the group whose "more" row was
// chosen, anchored at that row in the content's coordinates; the row's place
// accounts for the list's scroll.
func (s *GroupedMenuState) layoutMore(env *Env, gtx *layout.Context, es []gmEntry, listY int) (string, error) {
	if s.moreKey == "" {
		return "", nil
	}
	var rest []GroupedMenuItem
	for i := range es {
		if es[i].kind == gmMore && es[i].key == s.moreKey {
			rest = es[i].rest
		}
	}
	if rest == nil {
		s.more.Close()
		s.moreKey = ""
		return "", nil
	}
	items := make([]MenuItem, 0, len(rest))
	for i := range rest {
		it := MenuItem{ID: rest[i].ID, Label: rest[i].Label, Disabled: rest[i].Disabled}
		if rest[i].Checked {
			it.Icon = IconCheck
		}
		items = append(items, it)
	}
	anchor := s.moreRects[s.moreKey].Add(image.Pt(0, listY-s.scroll.Offset()))
	mr, err := s.more.Layout(env, gtx, MenuProps{Items: items, Anchor: anchor})
	if err != nil {
		return "", err
	}
	if mr.Closed {
		s.moreKey = ""
	}
	return mr.Chosen, nil
}

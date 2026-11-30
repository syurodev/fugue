package kit

import (
	"image"
	"strings"

	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// GroupedMenu is a searchable, grouped pick list on a Popover (FUG-125): a
// TextField Search on top, groups of rows under their headers, a check on the
// chosen row, a "more" row that opens the group's overflow as a Menu submenu,
// a disabled group with its reason, and a group still loading with a spinner
// row. The search is case-insensitive over each row's label and search text.
// The caller keeps the data and decides what a choice means; the piece keeps
// the widget state (UK-02) and rebuilds nothing but its rows each frame.

// GroupedMenuItem is one pickable row. ID is what a choice reports. Search is
// the extra text the query matches besides Label, such as a model id.
type GroupedMenuItem struct {
	ID        string
	Label     string
	Secondary string
	Search    string
	Checked   bool
	Disabled  bool
}

// GroupedMenuGroup is one headed group of rows. Note is a disabled row under
// the header, the reason the group has nothing to pick; Busy adds a spinner
// row. Pinned keeps the group's rows under any query, and HideOnSearch hides
// the group while the query is not empty.
type GroupedMenuGroup struct {
	ID           string
	Title        string
	Icon         IconName
	Note         string
	Busy         bool
	BusyLabel    string
	Items        []GroupedMenuItem
	Pinned       bool
	HideOnSearch bool
}

// GroupedMenuProps are the per-frame, caller-owned properties.
type GroupedMenuProps struct {
	Anchor      image.Rectangle
	Title       string
	Width       int
	Placeholder string
	Groups      []GroupedMenuGroup
	// MaxVisible is how many rows a group shows before the rest move into the
	// MoreLabel submenu; zero means eight.
	MaxVisible int
	MoreLabel  string
	EmptyLabel string
	// FooterMeasure and FooterContent are an optional block under the list.
	FooterMeasure func(gtx *layout.Context) image.Point
	FooterContent func(gtx *layout.Context)
	Inline        bool
}

// GroupedMenuResult is what happened in the frame. Chosen is the ID of the
// row the user chose; the menu has closed by then.
type GroupedMenuResult struct {
	Chosen string
	Closed bool
	// Size is the footprint of an inline menu.
	Size image.Point
}

// groupedMenuListRows caps the list viewport; longer content scrolls.
const groupedMenuListRows = 9

const defaultGroupedMenuVisible = 8

type gmKind uint8

const (
	gmHeader gmKind = iota
	gmItem
	gmNote
	gmBusy
	gmMore
)

type gmEntry struct {
	kind  gmKind
	key   string
	group int
	title string
	icon  IconName
	item  GroupedMenuItem
	rest  []GroupedMenuItem
}

// GroupedMenuState is the long-lived state of one grouped menu (UK-02).
type GroupedMenuState struct {
	pop    *PopoverState
	search *TextFieldState
	scroll *ScrollAreaState
	more   *MenuState
	spin   Spinner
	rows   map[string]*ListRowState
	// moreKey is the group whose overflow submenu is open.
	moreKey string
	// reveal asks the next frame to scroll the first checked row into view.
	reveal    bool
	moreRects map[string]image.Rectangle
}

// NewGroupedMenuState builds the state of one grouped menu.
func NewGroupedMenuState() *GroupedMenuState {
	return &GroupedMenuState{
		pop:       NewPopoverState(),
		search:    NewTextFieldState(),
		scroll:    NewScrollAreaState(),
		more:      NewMenuState(),
		rows:      map[string]*ListRowState{},
		moreRects: map[string]image.Rectangle{},
	}
}

// Open shows the menu with an empty search, scrolled to the top.
func (s *GroupedMenuState) Open() {
	s.search.SetText("")
	s.scroll.SetOffset(0)
	s.moreKey = ""
	s.reveal = true
	s.pop.Open()
}

// Close hides the menu and its submenu.
func (s *GroupedMenuState) Close() {
	s.more.Close()
	s.moreKey = ""
	s.pop.Close()
}

// IsOpen reports whether the menu is shown.
func (s *GroupedMenuState) IsOpen() bool { return s.pop.IsOpen() }

// SetQuery types text into the search field: a caller's reset or a scripted
// search in a shot.
func (s *GroupedMenuState) SetQuery(v string) { s.search.SetText(v) }

// Query is the text typed in the search field.
func (s *GroupedMenuState) Query() string { return strings.TrimSpace(s.search.Text()) }

func (s *GroupedMenuState) rowState(key string) *ListRowState {
	r, ok := s.rows[key]
	if !ok {
		r = NewListRowState()
		s.rows[key] = r
	}
	return r
}

func gmMatches(q string, it *GroupedMenuItem) bool {
	return strings.Contains(strings.ToLower(it.Label), q) || strings.Contains(strings.ToLower(it.Search), q)
}

// gmFilter is the group's rows under the query; a pinned group keeps all.
func gmFilter(g *GroupedMenuGroup, q string) []GroupedMenuItem {
	if q == "" || g.Pinned {
		return g.Items
	}
	var items []GroupedMenuItem
	for i := range g.Items {
		if gmMatches(q, &g.Items[i]) {
			items = append(items, g.Items[i])
		}
	}
	return items
}

// gmGroupEntries is one group's rows: its header, the first limit rows, the
// "more" row for the rest, then the reason and the spinner row.
func gmGroupEntries(gi int, g *GroupedMenuGroup, items []GroupedMenuItem, limit int) []gmEntry {
	var out []gmEntry
	if g.Title != "" {
		out = append(out, gmEntry{kind: gmHeader, key: "h:" + g.ID, group: gi, title: g.Title, icon: g.Icon})
	}
	shown := items[:min(len(items), limit)]
	for i := range shown {
		out = append(out, gmEntry{kind: gmItem, key: "i:" + g.ID + "\x1f" + shown[i].ID, group: gi, item: shown[i]})
	}
	if len(items) > limit {
		out = append(out, gmEntry{kind: gmMore, key: "m:" + g.ID, group: gi, rest: items[limit:]})
	}
	if g.Note != "" {
		out = append(out, gmEntry{kind: gmNote, key: "n:" + g.ID, group: gi, title: g.Note})
	}
	if g.Busy {
		out = append(out, gmEntry{kind: gmBusy, key: "b:" + g.ID, group: gi, title: g.BusyLabel})
	}
	return out
}

// gmEntries flattens the groups under the query into the rows of the list.
func gmEntries(p *GroupedMenuProps, query string) []gmEntry {
	q := strings.ToLower(query)
	limit := p.MaxVisible
	if limit <= 0 {
		limit = defaultGroupedMenuVisible
	}
	var out []gmEntry
	matched := false
	for gi := range p.Groups {
		g := &p.Groups[gi]
		if q != "" && g.HideOnSearch {
			continue
		}
		items := gmFilter(g, q)
		if q != "" && !g.Pinned {
			if len(items) == 0 {
				continue
			}
			matched = true
		}
		out = append(out, gmGroupEntries(gi, g, items, limit)...)
	}
	if q != "" && !matched && p.EmptyLabel != "" {
		out = append(out, gmEntry{kind: gmNote, key: "empty", group: -1, title: p.EmptyLabel})
	}
	return out
}

func gmEntryHeight(env *Env, gtx *layout.Context, e *gmEntry, first bool) int {
	if e.kind != gmHeader {
		return gtx.Dp(theme.Row)
	}
	h := labelLine(env, gtx, theme.TypeSmall()) + gtx.Dp(theme.SpaceSM)
	if !first {
		h += gtx.Dp(theme.SpaceXS)
	}
	return h
}

func gmTotalHeight(env *Env, gtx *layout.Context, es []gmEntry) int {
	total := 0
	for i := range es {
		total += gmEntryHeight(env, gtx, &es[i], i == 0)
	}
	return total
}

func (s *GroupedMenuState) viewport(env *Env, gtx *layout.Context, es []gmEntry) int {
	return min(gmTotalHeight(env, gtx, es), groupedMenuListRows*gtx.Dp(theme.Row))
}

func (s *GroupedMenuState) searchProps(p *GroupedMenuProps) *TextFieldProps {
	return &TextFieldProps{Variant: TextFieldSearch, Placeholder: p.Placeholder}
}

func (s *GroupedMenuState) measure(env *Env, gtx *layout.Context, p *GroupedMenuProps) image.Point {
	gap := gtx.Dp(theme.SpaceSM)
	es := gmEntries(p, s.Query())
	y := s.search.Measure(env, gtx, s.searchProps(p)).Size.Y + gap + s.viewport(env, gtx, es)
	if p.FooterMeasure != nil {
		y += gap + p.FooterMeasure(gtx).Y
	}
	return image.Pt(gtx.Constraints.Max.X, y)
}

// Layout runs the menu's frame; a closed menu does nothing.
func (s *GroupedMenuState) Layout(env *Env, gtx *layout.Context, p *GroupedMenuProps) (GroupedMenuResult, error) {
	var res GroupedMenuResult
	var layoutErr error

	pr, err := s.pop.Layout(env, gtx, &PopoverProps{
		Anchor:      p.Anchor,
		Title:       p.Title,
		Width:       p.Width,
		Inline:      p.Inline,
		FocusOnOpen: s.search.Tag(),
		Measure:     func(mg *layout.Context) image.Point { return s.measure(env, mg, p) },
		Content: func(cg *layout.Context) {
			chosen, cerr := s.content(env, cg, p)
			if cerr != nil && layoutErr == nil {
				layoutErr = cerr
			}
			if chosen != "" {
				res.Chosen = chosen
			}
		},
	})
	res.Size = pr.Size
	if err != nil {
		return res, err
	}
	if layoutErr != nil {
		return res, layoutErr
	}
	if res.Chosen != "" {
		s.Close()
		res.Closed = true
	}
	if pr.Closed {
		s.Close()
		res.Closed = true
	}
	return res, nil
}

func (s *GroupedMenuState) content(env *Env, gtx *layout.Context, p *GroupedMenuProps) (string, error) {
	w := gtx.Constraints.Max.X
	gap := gtx.Dp(theme.SpaceSM)
	es := gmEntries(p, s.Query())
	var chosen string
	var firstErr error

	sp := s.searchProps(p)
	tfH := s.search.Measure(env, gtx, sp).Size.Y
	env.Offset(gtx, image.Pt(0, 0), func(g *layout.Context) {
		lg := *g
		lg.Constraints = layout.Constraints{Min: image.Pt(w, 0), Max: image.Pt(w, tfH)}
		if _, err := s.search.Layout(env, &lg, sp); err != nil {
			firstErr = err
		}
	})

	listY := tfH + gap
	vh := s.viewport(env, gtx, es)
	s.revealChecked(env, gtx, es, vh)
	env.Offset(gtx, image.Pt(0, listY), func(g *layout.Context) {
		lg := *g
		lg.Constraints = layout.Constraints{Min: image.Pt(w, vh), Max: image.Pt(w, vh)}
		s.scroll.Layout(env, &lg, ScrollAreaProps{Axis: layout.Vertical}, func(cg *layout.Context) layout.Dimensions {
			id, err := s.drawEntries(env, cg, p, es, w)
			if err != nil && firstErr == nil {
				firstErr = err
			}
			if id != "" {
				chosen = id
			}
			return layout.Dimensions{Size: image.Pt(w, gmTotalHeight(env, cg, es))}
		})
	})
	if p.FooterContent != nil {
		env.Offset(gtx, image.Pt(0, listY+vh+gap), func(g *layout.Context) { p.FooterContent(g) })
	}
	if id, err := s.layoutMore(env, gtx, es, listY); err != nil && firstErr == nil {
		firstErr = err
	} else if id != "" {
		chosen = id
	}
	return chosen, firstErr
}

// revealChecked runs once per open: a checked row below the fold scrolls up
// until it shows, with the rows above it as context; otherwise the list stays
// at its top, so the first group's header is in view.
func (s *GroupedMenuState) revealChecked(env *Env, gtx *layout.Context, es []gmEntry, vh int) {
	if !s.reveal {
		return
	}
	s.reveal = false
	y := 0
	for i := range es {
		h := gmEntryHeight(env, gtx, &es[i], i == 0)
		if es[i].kind == gmItem && es[i].item.Checked {
			if y+h > vh {
				s.scroll.SetOffset(max(0, y-2*gtx.Dp(theme.Row)))
			}
			return
		}
		y += h
	}
}

// ScrollOffset is the list's scroll in pixels.
func (s *GroupedMenuState) ScrollOffset() int { return s.scroll.Offset() }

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

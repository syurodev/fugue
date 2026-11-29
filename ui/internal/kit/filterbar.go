package kit

import (
	"fmt"
	"image"
	"maps"
	"time"

	"gioui.org/io/event"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// FilterBar exists so list views (such as Workspace Memory, sessions, or tasks)
// share one domain-free search + Filters Popover + Clear action rather than
// building ad-hoc toolbars per screen. The bar renders a full-width search
// field beside one Filters button whose Popover holds the vertical labeled
// Select filters and Clear filters action, debouncing typed search queries
// through the injected frame clock (Env.Now) without timers or goroutines
// (UK-02, UK-06).
//
//	dims, res, err := bar.Layout(env, gtx, kit.FilterBarProps{
//	    SearchPlaceholder: "Search…",
//	    Filters: []kit.FilterSelect{{ID: "kind", Placeholder: "Kind", Options: opts}},
//	})

const defaultFilterDebounce = 200 * time.Millisecond

// FilterSelect describes one Select filter in a FilterBar.
type FilterSelect struct {
	ID          string
	Placeholder string
	Options     []SelectOption
	Selected    string
}

// FilterBarProps configures a FilterBar for one frame (UK-02).
type FilterBarProps struct {
	SearchPlaceholder string
	Filters           []FilterSelect
	ClearLabel        string
	Debounce          time.Duration
	Disabled          bool
}

// FilterState is the emitted query and per-filter selections.
type FilterState struct {
	Query    string
	Selected map[string]string
}

// FilterBarResult reports what changed in the frame (UK-06).
type FilterBarResult struct {
	Changed bool
	State   FilterState
}

// FilterBarState holds the long-lived state of one FilterBar (UK-02).
type FilterBarState struct {
	search       *TextFieldState
	filtersBtn   *ButtonState
	popover      *PopoverState
	selects      []*SelectState
	clearBtn     *ButtonState
	lastQuery    string
	emittedQuery string
	pending      bool
	emitAt       time.Time
}

// NewFilterBarState builds a FilterBarState.
func NewFilterBarState() *FilterBarState {
	return &FilterBarState{
		search:     NewTextFieldState(),
		filtersBtn: NewButtonState(),
		popover:    NewPopoverState(),
		clearBtn:   NewButtonState(),
	}
}

// SearchTag returns the search TextField's input tag.
func (s *FilterBarState) SearchTag() event.Tag { return s.search.Tag() }

// FiltersTag returns the Filters button's input tag.
func (s *FilterBarState) FiltersTag() event.Tag { return s.filtersBtn.Tag() }

// ClearTag returns the Clear filters button's input tag.
func (s *FilterBarState) ClearTag() event.Tag { return s.clearBtn.Tag() }

// OpenPopover opens the filter popover.
func (s *FilterBarState) OpenPopover() { s.popover.Open() }

// ClosePopover closes the filter popover.
func (s *FilterBarState) ClosePopover() { s.popover.Close() }

// PopoverOpen reports whether the filter popover is open.
func (s *FilterBarState) PopoverOpen() bool { return s.popover.IsOpen() }

// SelectTag returns the i-th Select's input tag if allocated.
func (s *FilterBarState) SelectTag(i int) event.Tag {
	if i < 0 || i >= len(s.selects) {
		return nil
	}
	return s.selects[i].Tag()
}

// Query returns the current search input text.
func (s *FilterBarState) Query() string { return s.search.Text() }

// SetQuery sets the search input text and synchronizes the emitted query.
func (s *FilterBarState) SetQuery(q string) {
	s.search.SetText(q)
	s.lastQuery = q
	s.emittedQuery = q
	s.pending = false
}

func (s *FilterBarState) ensureSelects(n int) {
	for len(s.selects) < n {
		s.selects = append(s.selects, NewSelectState())
	}
}

// Layout draws the full-width search field and Filters Popover button and
// reports debounced query or immediate filter changes.
func (s *FilterBarState) Layout(env *Env, gtx *layout.Context, p FilterBarProps) (layout.Dimensions, FilterBarResult, error) {
	s.ensureSelects(len(p.Filters))
	debounce := p.Debounce
	if debounce <= 0 {
		debounce = defaultFilterDebounce
	}
	selected, activeCount := collectSelected(p.Filters)
	var res FilterBarResult
	var firstErr error
	noteErr := func(err error) {
		if err != nil && firstErr == nil {
			firstErr = err
		}
	}

	searchW, btnPos, btnSize, rowSize := s.rowGeometry(env, gtx, p, activeCount)
	s.layoutSearchControl(env, gtx, p, searchW, rowSize.Y, debounce, &res, noteErr)
	s.layoutFiltersControl(env, gtx, btnPos, activeCount, p.Disabled, noteErr)
	s.layoutFiltersPopover(env, gtx, p, btnPos, btnSize, selected, activeCount > 0, &res, noteErr)

	s.flushDebounce(env, &res)
	res.State = FilterState{
		Query:    s.emittedQuery,
		Selected: maps.Clone(selected),
	}
	return layout.Dimensions{Size: rowSize}, res, firstErr
}

func collectSelected(filters []FilterSelect) (map[string]string, int) {
	selected := make(map[string]string, len(filters))
	activeCount := 0
	for _, f := range filters {
		selected[f.ID] = f.Selected
		if f.Selected != "" {
			activeCount++
		}
	}
	return selected, activeCount
}

func filterButtonProps(activeCount int, disabled bool) ButtonProps {
	label := "Filters"
	if activeCount > 0 {
		label = fmt.Sprintf("Filters · %d", activeCount)
	}
	return ButtonProps{
		Text:     label,
		Icon:     IconListFilter,
		Variant:  Secondary,
		Size:     SizeSM,
		Disabled: disabled,
	}
}

func filterClearProps(p FilterBarProps, hasActive bool) ButtonProps {
	clearLabel := p.ClearLabel
	if clearLabel == "" {
		clearLabel = "Clear filters"
	}
	return ButtonProps{
		Text:     clearLabel,
		Variant:  Ghost,
		Size:     SizeSM,
		Disabled: p.Disabled || !hasActive,
	}
}

func (s *FilterBarState) rowGeometry(env *Env, gtx *layout.Context, p FilterBarProps, activeCount int) (int, image.Point, image.Point, image.Point) {
	btnProps := filterButtonProps(activeCount, p.Disabled)
	btnSize := s.filtersBtn.Measure(env, gtx, btnProps).Size
	gap := gtx.Dp(theme.SpaceSM)
	maxW := gtx.Constraints.Max.X
	searchW := max(0, maxW-btnSize.X-gap)
	searchProps := filterSearchProps(p)
	searchGtx := *gtx
	searchGtx.Constraints.Min.X = searchW
	searchGtx.Constraints.Max.X = searchW
	searchSize := s.search.Measure(env, &searchGtx, &searchProps).Size
	rowH := max(searchSize.Y, btnSize.Y)
	rowW := searchW + gap + btnSize.X
	if maxW > 0 {
		rowW = maxW
	}
	btnPos := image.Pt(searchW+gap, (rowH-btnSize.Y)/2)
	return searchW, btnPos, btnSize, image.Pt(rowW, rowH)
}

func (s *FilterBarState) layoutSearchControl(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	searchW int,
	rowH int,
	debounce time.Duration,
	res *FilterBarResult,
	noteErr func(error),
) {
	searchProps := filterSearchProps(p)
	sg := *gtx
	sg.Constraints.Min.X = searchW
	sg.Constraints.Max.X = searchW
	searchSize := s.search.Measure(env, &sg, &searchProps).Size
	env.Offset(gtx, image.Pt(0, (rowH-searchSize.Y)/2), func(g *layout.Context) {
		fg := *g
		fg.Constraints.Min.X = searchW
		fg.Constraints.Max.X = searchW
		ev, err := s.search.Layout(env, &fg, &searchProps)
		noteErr(err)
		s.handleSearchEvent(env, ev, debounce, res)
	})
}

func (s *FilterBarState) layoutFiltersControl(
	env *Env,
	gtx *layout.Context,
	btnPos image.Point,
	activeCount int,
	disabled bool,
	noteErr func(error),
) {
	s.popover.SetOpener(s.filtersBtn.Tag())
	btnProps := filterButtonProps(activeCount, disabled)
	env.Offset(gtx, btnPos, func(g *layout.Context) {
		clicked, err := s.filtersBtn.Layout(env, g, btnProps)
		noteErr(err)
		if clicked {
			if s.popover.IsOpen() {
				s.popover.Close()
			} else {
				s.popover.Open()
			}
		}
	})
}

func (s *FilterBarState) layoutFiltersPopover(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	btnPos image.Point,
	btnSize image.Point,
	selected map[string]string,
	anySelected bool,
	res *FilterBarResult,
	noteErr func(error),
) {
	hasActive := s.search.Text() != "" || s.emittedQuery != "" || anySelected
	clearProps := filterClearProps(p, hasActive)
	popW := gtx.Dp(theme.SidebarWidth)
	if gtx.Constraints.Max.X > 0 {
		popW = min(popW, gtx.Constraints.Max.X)
	}
	focusTag := s.clearBtn.Tag()
	if len(s.selects) > 0 {
		focusTag = s.selects[0].Tag()
	}
	_, err := s.popover.Layout(env, gtx, &PopoverProps{
		Anchor:      image.Rectangle{Min: btnPos, Max: btnPos.Add(btnSize)},
		Title:       "Filters",
		Width:       popW,
		FocusOnOpen: focusTag,
		Measure: func(mg *layout.Context) image.Point {
			return s.measurePopoverContent(env, mg, p, clearProps)
		},
		Content: func(cg *layout.Context) {
			s.layoutPopoverContent(env, cg, p, clearProps, selected, res, noteErr)
		},
	})
	noteErr(err)
}

func (s *FilterBarState) measurePopoverContent(env *Env, gtx *layout.Context, p FilterBarProps, clearProps ButtonProps) image.Point {
	gap := gtx.Dp(theme.SpaceSM)
	y := 0
	for i := range p.Filters {
		sp := filterSelectProps(p.Filters[i], p.Disabled)
		y += s.selects[i].Measure(env, gtx, &sp).Size.Y + gap
	}
	y += s.clearBtn.Measure(env, gtx, clearProps).Size.Y
	return image.Pt(gtx.Constraints.Max.X, y)
}

func (s *FilterBarState) layoutPopoverContent(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	clearProps ButtonProps,
	selected map[string]string,
	res *FilterBarResult,
	noteErr func(error),
) {
	gap := gtx.Dp(theme.SpaceSM)
	y := 0
	for i := range p.Filters {
		f := p.Filters[i]
		sp := filterSelectProps(f, p.Disabled)
		h := s.selects[i].Measure(env, gtx, &sp).Size.Y
		env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
			selRes, err := s.selects[i].Layout(env, g, &sp)
			noteErr(err)
			if selRes.Changed {
				selected[f.ID] = selRes.Value
				res.Changed = true
			}
		})
		y += h + gap
	}
	env.Offset(gtx, image.Pt(0, y), func(g *layout.Context) {
		clicked, err := s.clearBtn.Layout(env, g, clearProps)
		noteErr(err)
		if clicked {
			s.clearAll(selected, res)
		}
	})
}

func filterSelectProps(f FilterSelect, disabled bool) SelectProps {
	return SelectProps{
		Label:       f.Placeholder,
		Placeholder: f.Placeholder,
		Options:     f.Options,
		Value:       f.Selected,
		Disabled:    disabled,
		Block:       true,
	}
}

func (s *FilterBarState) handleSearchEvent(env *Env, ev FieldEvents, debounce time.Duration, res *FilterBarResult) {
	cur := s.search.Text()
	if ev.Submitted {
		s.lastQuery = cur
		if s.emittedQuery != cur || s.pending {
			s.emittedQuery = cur
			s.pending = false
			res.Changed = true
		}
		return
	}
	if !ev.Changed && cur == s.lastQuery {
		return
	}
	s.lastQuery = cur
	if cur == "" && s.emittedQuery != "" {
		s.emittedQuery = ""
		s.pending = false
		res.Changed = true
		return
	}
	if cur != s.emittedQuery {
		s.pending = true
		s.emitAt = env.Now().Add(debounce)
		env.Keep()
	}
}

func (s *FilterBarState) clearAll(selected map[string]string, res *FilterBarResult) {
	s.search.SetText("")
	s.lastQuery = ""
	s.emittedQuery = ""
	s.pending = false
	for k := range selected {
		selected[k] = ""
	}
	res.Changed = true
}

func (s *FilterBarState) flushDebounce(env *Env, res *FilterBarResult) {
	if !s.pending {
		return
	}
	if env.Now().Before(s.emitAt) {
		env.Keep()
		return
	}
	s.pending = false
	if s.emittedQuery != s.lastQuery {
		s.emittedQuery = s.lastQuery
		res.Changed = true
	}
}

func filterSearchProps(p FilterBarProps) TextFieldProps {
	ph := p.SearchPlaceholder
	if ph == "" {
		ph = "Search…"
	}
	return TextFieldProps{Placeholder: ph, Variant: TextFieldSearch, Disabled: p.Disabled}
}

// Measure returns the FilterBar's bounding box for a single unclipped layout pass.
func (s *FilterBarState) Measure(env *Env, gtx *layout.Context, p FilterBarProps) image.Point {
	s.ensureSelects(len(p.Filters))
	_, activeCount := collectSelected(p.Filters)
	_, _, _, rowSize := s.rowGeometry(env, gtx, p, activeCount)
	return rowSize
}

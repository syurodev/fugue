package kit

import (
	"image"
	"maps"
	"time"

	"gioui.org/io/event"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// FilterBar exists so list views (such as Workspace Memory, sessions, or tasks)
// share one domain-free search + N Select filter strip with a Clear action
// rather than building ad-hoc toolbars per screen. It owns only the query and
// selected filter values it emits, debouncing typed search queries through the
// injected frame clock (Env.Now) without timers or goroutines (UK-02, UK-06).
//
//	dims, res, err := bar.Layout(env, gtx, kit.FilterBarProps{
//	    SearchPlaceholder: "Search…",
//	    Filters: []kit.FilterSelect{{ID: "kind", Placeholder: "All kinds", Options: opts}},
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
		search:   NewTextFieldState(),
		clearBtn: NewButtonState(),
	}
}

// SearchTag returns the search TextField's input tag.
func (s *FilterBarState) SearchTag() event.Tag { return s.search.Tag() }

// ClearTag returns the Clear button's input tag.
func (s *FilterBarState) ClearTag() event.Tag { return s.clearBtn.Tag() }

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

// Layout draws the search field, filter Selects, and Clear button in a wrapping
// FlowRow and reports debounced query or immediate filter changes.
func (s *FilterBarState) Layout(env *Env, gtx *layout.Context, p FilterBarProps) (layout.Dimensions, FilterBarResult, error) {
	s.ensureSelects(len(p.Filters))
	debounce := p.Debounce
	if debounce <= 0 {
		debounce = defaultFilterDebounce
	}
	selected, anySelected := collectSelected(p.Filters)
	var res FilterBarResult
	var firstErr error
	noteErr := func(err error) {
		if err != nil && firstErr == nil {
			firstErr = err
		}
	}

	items := s.buildFlowItems(env, gtx, p, debounce, selected, anySelected, &res, noteErr)
	dims := FlowRow(gtx, gtx.Dp(theme.SpaceMD), gtx.Dp(theme.SpaceSM), items)
	s.flushDebounce(env, &res)
	res.State = FilterState{
		Query:    s.emittedQuery,
		Selected: maps.Clone(selected),
	}
	return dims, res, firstErr
}

func collectSelected(filters []FilterSelect) (map[string]string, bool) {
	selected := make(map[string]string, len(filters))
	anySelected := false
	for _, f := range filters {
		selected[f.ID] = f.Selected
		if f.Selected != "" {
			anySelected = true
		}
	}
	return selected, anySelected
}

func (s *FilterBarState) buildFlowItems(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	debounce time.Duration,
	selected map[string]string,
	anySelected bool,
	res *FilterBarResult,
	noteErr func(error),
) []FlowItem {
	items := make([]FlowItem, 0, len(p.Filters)+2)
	items = append(items, s.searchFlowItem(env, gtx, p, debounce, res, noteErr))
	for i := range p.Filters {
		items = append(items, s.filterSelectItem(env, gtx, p.Filters[i], p.Disabled, i, selected, res, noteErr))
	}
	items = append(items, s.clearFlowItem(env, gtx, p, selected, anySelected, res, noteErr))
	return items
}

func (s *FilterBarState) searchFlowItem(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	debounce time.Duration,
	res *FilterBarResult,
	noteErr func(error),
) FlowItem {
	searchProps := filterSearchProps(p)
	searchGtx := *gtx
	searchGtx.Constraints.Min.X = min(gtx.Dp(theme.SidebarWidth), gtx.Constraints.Max.X)
	return FlowItem{
		Size: s.search.Measure(env, &searchGtx, &searchProps).Size,
		Draw: func(g *layout.Context) {
			g.Constraints.Min.X = g.Constraints.Max.X
			ev, err := s.search.Layout(env, g, &searchProps)
			noteErr(err)
			s.handleSearchEvent(env, ev, debounce, res)
		},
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

func (s *FilterBarState) filterSelectItem(
	env *Env,
	gtx *layout.Context,
	f FilterSelect,
	disabled bool,
	idx int,
	selected map[string]string,
	res *FilterBarResult,
	noteErr func(error),
) FlowItem {
	sel := s.selects[idx]
	selProps := SelectProps{Placeholder: f.Placeholder, Options: f.Options, Value: f.Selected, Disabled: disabled}
	return FlowItem{
		Size: sel.Measure(env, gtx, &selProps).Size,
		Draw: func(g *layout.Context) {
			selRes, err := sel.Layout(env, g, &selProps)
			noteErr(err)
			if selRes.Changed {
				selected[f.ID] = selRes.Value
				res.Changed = true
			}
		},
	}
}

func (s *FilterBarState) clearFlowItem(
	env *Env,
	gtx *layout.Context,
	p FilterBarProps,
	selected map[string]string,
	anySelected bool,
	res *FilterBarResult,
	noteErr func(error),
) FlowItem {
	clearLabel := p.ClearLabel
	if clearLabel == "" {
		clearLabel = "Clear filters"
	}
	hasActive := s.search.Text() != "" || s.emittedQuery != "" || anySelected
	clearProps := ButtonProps{
		Text:     clearLabel,
		Variant:  Ghost,
		Size:     SizeMD,
		Disabled: p.Disabled || !hasActive,
	}
	return FlowItem{
		Size: s.clearBtn.Measure(env, gtx, clearProps).Size,
		Draw: func(g *layout.Context) {
			clicked, err := s.clearBtn.Layout(env, g, clearProps)
			noteErr(err)
			if clicked {
				s.clearAll(selected, res)
			}
		},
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
	clearLabel := p.ClearLabel
	if clearLabel == "" {
		clearLabel = "Clear filters"
	}
	searchProps := TextFieldProps{Placeholder: p.SearchPlaceholder, Variant: TextFieldSearch}
	if searchProps.Placeholder == "" {
		searchProps.Placeholder = "Search…"
	}
	searchGtx := *gtx
	searchGtx.Constraints.Min.X = min(gtx.Dp(theme.SidebarWidth), gtx.Constraints.Max.X)
	items := make([]FlowItem, 0, len(p.Filters)+2)
	items = append(items, FlowItem{Size: s.search.Measure(env, &searchGtx, &searchProps).Size})
	for i := range p.Filters {
		selProps := SelectProps{Placeholder: p.Filters[i].Placeholder, Options: p.Filters[i].Options, Value: p.Filters[i].Selected}
		items = append(items, FlowItem{Size: s.selects[i].Measure(env, gtx, &selProps).Size})
	}
	items = append(items, FlowItem{Size: s.clearBtn.Measure(env, gtx, ButtonProps{Text: clearLabel, Variant: Ghost, Size: SizeMD}).Size})
	_, size := FlowPlace(gtx.Constraints.Max.X, gtx.Dp(theme.SpaceMD), gtx.Dp(theme.SpaceSM), items)
	return size
}

package kit

import (
	"fmt"
	"testing"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	gmClaude      = "claude"
	gmCodex       = "codex"
	gmClaudeTitle = "Claude"
	gmCodexTitle  = "Codex"
	gmTitle       = "Model"
	gmOne         = "one"
	gmCustom      = "custom"
	gmMoreLabel   = "More models"
	gmVendor      = "Vendor one"
)

func gmItems(prefix string, n int) []GroupedMenuItem {
	out := make([]GroupedMenuItem, 0, n)
	for i := range n {
		out = append(out, GroupedMenuItem{
			ID: fmt.Sprintf("%s-%d", prefix, i), Label: fmt.Sprintf("%s model %d", prefix, i), Search: fmt.Sprintf("%s-id-%d", prefix, i),
		})
	}
	return out
}

func gmCount(es []gmEntry, k gmKind) int {
	n := 0
	for i := range es {
		if es[i].kind == k {
			n++
		}
	}
	return n
}

func TestGroupedMenuSearchFiltersAcrossGroupsCaseInsensitively(t *testing.T) {
	t.Parallel()
	p := &GroupedMenuProps{Groups: []GroupedMenuGroup{
		{ID: gmClaude, Title: gmClaudeTitle, Items: []GroupedMenuItem{{ID: "a", Label: "Opus 5", Search: "claude-opus-5"}, {ID: "b", Label: "Haiku", Search: "claude-haiku"}}},
		{ID: gmCodex, Title: gmCodexTitle, Items: []GroupedMenuItem{{ID: "c", Label: "GPT Opus-like", Search: "gpt-9"}, {ID: "d", Label: "Mini", Search: "gpt-mini"}}},
	}}
	es := gmEntries(p, "OPUS")
	var ids []string
	for i := range es {
		if es[i].kind == gmItem {
			ids = append(ids, es[i].item.ID)
		}
	}
	if len(ids) != 2 || ids[0] != "a" || ids[1] != "c" {
		t.Fatalf("matches = %v, want a (label of claude) and c (label of codex)", ids)
	}
	if got := gmCount(es, gmHeader); got != 2 {
		t.Fatalf("headers = %d, want both groups that still have a match", got)
	}
	// The match also reads the search text, which carries the model id.
	if es = gmEntries(p, "gpt-mini"); gmCount(es, gmItem) != 1 || es[1].item.ID != "d" {
		t.Fatalf("id match entries = %+v", es)
	}
	if es = gmEntries(p, "zzz"); gmCount(es, gmItem) != 0 {
		t.Fatalf("no-match entries = %+v", es)
	}
}

func TestGroupedMenuPastEightRowsShowsMoreModels(t *testing.T) {
	t.Parallel()
	p := &GroupedMenuProps{MoreLabel: "More models", Groups: []GroupedMenuGroup{
		{ID: gmClaude, Title: gmClaudeTitle, Items: gmItems(gmClaude, 8)},
		{ID: gmCodex, Title: gmCodexTitle, Items: gmItems(gmCodex, 11)},
	}}
	es := gmEntries(p, "")
	if got := gmCount(es, gmItem); got != 16 {
		t.Fatalf("shown rows = %d, want 8 + 8", got)
	}
	if got := gmCount(es, gmMore); got != 1 {
		t.Fatalf("more rows = %d, want one, for the group past eight", got)
	}
	for i := range es {
		if es[i].kind == gmMore && (es[i].group != 1 || len(es[i].rest) != 3) {
			t.Fatalf("more entry = %+v, want codex with 3 left over", es[i])
		}
	}
}

func TestGroupedMenuNoteBusyPinnedAndHiddenOnSearch(t *testing.T) {
	t.Parallel()
	p := &GroupedMenuProps{EmptyLabel: "none", Groups: []GroupedMenuGroup{
		{ID: "recent", Title: "Recent", HideOnSearch: true, Items: gmItems("r", 1)},
		{ID: gmClaude, Title: gmClaudeTitle, Note: "Signed out"},
		{ID: gmCodex, Title: gmCodexTitle, Busy: true, BusyLabel: "Refreshing…", Items: gmItems(gmCodex, 1)},
		{ID: gmCustom, Pinned: true, Items: []GroupedMenuItem{{ID: gmCustom, Label: "Custom model…"}}},
	}}
	es := gmEntries(p, "")
	if gmCount(es, gmNote) != 1 || gmCount(es, gmBusy) != 1 || gmCount(es, gmHeader) != 3 {
		t.Fatalf("empty-query entries = %+v, want a note row, a spinner row and three headers", es)
	}
	es = gmEntries(p, "nothing-matches")
	if gmCount(es, gmItem) != 1 || gmCount(es, gmNote) != 1 || gmCount(es, gmBusy) != 0 || gmCount(es, gmHeader) != 0 {
		t.Fatalf("searched entries = %+v, want only the pinned row and the empty label", es)
	}
}

func TestGroupedMenuOpensAndClosesWithoutError(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewGroupedMenuState()
	p := &GroupedMenuProps{
		Title: gmTitle, Width: 320, Placeholder: "Search", MoreLabel: gmMoreLabel,
		Groups: []GroupedMenuGroup{{ID: gmClaude, Title: gmClaudeTitle, Busy: true, Items: gmItems(gmClaude, 10)}},
	}
	st.Open()
	if !st.IsOpen() {
		t.Fatal("Open did not show the menu")
	}
	for range 3 {
		h.frameSize(t, 600, 600)
		if _, err := st.Layout(h.env, &h.gtx, p); err != nil {
			t.Fatalf("layout: %v", err)
		}
		h.end()
	}
	st.search.SetText("claude model 3")
	if st.Query() != "claude model 3" {
		t.Fatalf("query = %q", st.Query())
	}
	st.Close()
	if st.IsOpen() {
		t.Fatal("Close left the menu shown")
	}
}

func gmOpenFrames(t *testing.T, h *harness, st *GroupedMenuState, p *GroupedMenuProps) {
	t.Helper()
	for range 3 {
		h.frameSize(t, 600, 600)
		if _, err := st.Layout(h.env, &h.gtx, p); err != nil {
			t.Fatalf("layout: %v", err)
		}
		h.end()
	}
}

func TestGroupedMenuOpensAtTheTopOrAtTheCheckedRowAndResetsEachOpen(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewGroupedMenuState()
	items := gmItems(gmOne, 30)
	props := &GroupedMenuProps{Title: gmTitle, Width: 320, MoreLabel: gmMoreLabel, MaxVisible: 40, Groups: []GroupedMenuGroup{{ID: gmOne, Title: gmVendor, Items: items}}}

	// A checked row inside the first screenful: the list opens at its top, so
	// the group's header shows.
	items[2].Checked = true
	st.Open()
	gmOpenFrames(t, h, st, props)
	if got := st.ScrollOffset(); got != 0 {
		t.Fatalf("offset = %d, want 0 with the header and the checked row in view", got)
	}

	// A checked row far below the fold scrolls into view on open.
	items[2].Checked, items[25].Checked = false, true
	st.Close()
	st.Open()
	gmOpenFrames(t, h, st, props)
	off := st.ScrollOffset()
	rowH := h.gtx.Dp(theme.Row)
	if off <= 0 || off > 25*rowH || 25*rowH+rowH > off+9*rowH+h.gtx.Dp(theme.SpaceLG) {
		t.Fatalf("offset = %d, want the row 25 in a 9-row viewport", off)
	}

	// Opening again starts over: the offset from the last open is gone.
	items[25].Checked, items[1].Checked = false, true
	st.Close()
	st.Open()
	gmOpenFrames(t, h, st, props)
	if got := st.ScrollOffset(); got != 0 {
		t.Fatalf("offset after reopen = %d, want 0", got)
	}
}

func TestGroupedMenuTabsFilterAndSearchAcrossAllVendors(t *testing.T) {
	t.Parallel()
	p := &GroupedMenuProps{
		Tabs: []GroupedMenuTab{
			{ID: gmClaude, Label: gmClaudeTitle, Icon: IconVendorClaude},
			{ID: gmCodex, Label: gmCodexTitle, Icon: IconVendorCodex},
		},
		ActiveTab: gmCodex,
		Groups: []GroupedMenuGroup{
			{ID: gmClaude, Title: gmClaudeTitle, Icon: IconVendorClaude, Items: []GroupedMenuItem{{ID: "c1", Label: "Opus"}}},
			{ID: gmCodex, Title: gmCodexTitle, Icon: IconVendorCodex, Items: []GroupedMenuItem{{ID: "x1", Label: "GPT-5"}}},
			{ID: gmCustom, Pinned: true, Items: []GroupedMenuItem{{ID: gmCustom, Label: "Custom model"}}},
		},
	}

	// Empty query: filters to ActiveTab (omitting redundant header) and keeps Pinned.
	es := gmEntries(p, "")
	if gmCount(es, gmHeader) != 0 {
		t.Fatalf("headers = %d, want 0 when ActiveTab hides redundant group header", gmCount(es, gmHeader))
	}
	if gmCount(es, gmItem) != 2 || es[0].item.ID != "x1" || es[1].item.ID != gmCustom {
		t.Fatalf("entries for active codex tab = %+v, want [x1, custom]", es)
	}

	// Non-empty query searches across all vendor groups regardless of ActiveTab.
	es = gmEntries(p, "opus")
	if gmCount(es, gmHeader) != 1 || gmCount(es, gmItem) != 2 || es[1].item.ID != "c1" {
		t.Fatalf("search entries = %+v, want claude header + c1 + pinned custom", es)
	}
}

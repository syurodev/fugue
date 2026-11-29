package kit

import (
	"image"
	"testing"
	"time"

	"gioui.org/io/key"
	"gioui.org/io/pointer"
)

const (
	testKindLabel = "Kind"
	testKindFact  = "fact"
)

func TestFilterBarDebounceAndClear(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	bar := NewFilterBarState()
	props := FilterBarProps{
		SearchPlaceholder: "Search entries…",
		Debounce:          200 * time.Millisecond,
		Filters: []FilterSelect{
			{
				ID:          "kind",
				Placeholder: testKindLabel,
				Options: []SelectOption{
					{ID: "", Label: "All kinds"},
					{ID: testKindFact, Label: "Fact"},
				},
			},
		},
	}

	assertFilterLayout(t, h, bar, props, false, "")

	bar.search.SetText("auth")
	assertFilterLayout(t, h, bar, props, false, "")

	h.now = h.now.Add(100 * time.Millisecond)
	assertFilterLayout(t, h, bar, props, false, "")

	h.now = h.now.Add(120 * time.Millisecond)
	assertFilterLayout(t, h, bar, props, true, "auth")

	props.Filters[0].Selected = testKindFact
	h.frameSize(t, 700, 120)
	if _, _, err := bar.Layout(h.env, &h.gtx, props); err != nil {
		t.Fatalf("FilterBar pre-clear layout: %v", err)
	}
	h.gtx.Execute(key.FocusCmd{Tag: bar.ClearTag()})
	h.router.Frame(&h.ops)

	h.router.Queue(
		key.Event{Name: key.NameReturn, State: key.Press},
		key.Event{Name: key.NameReturn, State: key.Release},
	)
	res := assertFilterLayout(t, h, bar, props, true, "")
	if res.State.Selected["kind"] != "" {
		t.Fatalf("expected cleared kind filter, got %+v", res)
	}
}

func assertFilterLayout(t *testing.T, h *harness, bar *FilterBarState, props FilterBarProps, wantChanged bool, wantQuery string) FilterBarResult {
	t.Helper()
	h.frameSize(t, 700, 120)
	_, res, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatalf("FilterBar layout: %v", err)
	}
	if res.Changed != wantChanged || res.State.Query != wantQuery {
		t.Fatalf("FilterBar result = %+v, want (changed=%v query=%q)", res, wantChanged, wantQuery)
	}
	h.router.Frame(&h.ops)
	return res
}

func TestFilterBarSelectEmitsImmediately(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	bar := NewFilterBarState()
	props := FilterBarProps{
		Filters: []FilterSelect{
			{
				ID:          "author",
				Placeholder: "Author",
				Options: []SelectOption{
					{ID: "user", Label: "User"},
					{ID: "agent", Label: "Agent"},
				},
			},
		},
	}

	h.frameSize(t, 600, 120)
	_, _, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatal(err)
	}
	h.gtx.Execute(key.FocusCmd{Tag: bar.SelectTag(0)})
	h.router.Frame(&h.ops)

	// Open Select via keyboard Down arrow and verify dropdown opens.
	h.router.Queue(
		key.Event{Name: key.NameDownArrow, State: key.Press},
	)
	h.frameSize(t, 600, 300)
	_, _, err = bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatal(err)
	}
	h.router.Frame(&h.ops)

	if !bar.selects[0].IsOpen() {
		t.Fatal("expected Select dropdown to open on Down arrow")
	}
	// Press Down + Return to choose the second option (agent) or first option (user).
	h.router.Queue(
		key.Event{Name: key.NameReturn, State: key.Press},
		key.Event{Name: key.NameReturn, State: key.Release},
	)
	h.frameSize(t, 600, 300)
	_, res, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatal(err)
	}
	if !res.Changed || res.State.Selected["author"] != "user" {
		t.Fatalf("expected author=user selection, got %+v", res)
	}
	_ = image.Point{}
	_ = pointer.Press
}

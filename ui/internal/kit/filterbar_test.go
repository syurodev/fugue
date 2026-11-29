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
	bar.OpenPopover()
	h.frameSize(t, 700, 420)
	h.env.TrackInput(&h.gtx)
	if _, _, err := bar.Layout(h.env, &h.gtx, props); err != nil {
		t.Fatalf("FilterBar pre-clear layout: %v", err)
	}
	h.gtx.Execute(key.FocusCmd{Tag: bar.ClearTag()})
	h.env.FrameEnd(&h.gtx)
	h.router.Frame(&h.ops)

	h.router.Queue(
		key.Event{Name: key.NameReturn, State: key.Press},
		key.Event{Name: key.NameReturn, State: key.Release},
	)
	h.frameSize(t, 700, 420)
	h.env.TrackInput(&h.gtx)
	_, res, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatalf("FilterBar clear layout: %v", err)
	}
	h.env.FrameEnd(&h.gtx)
	if !res.Changed || res.State.Query != "" || res.State.Selected["kind"] != "" {
		t.Fatalf("expected cleared filter state, got %+v", res)
	}
	h.router.Frame(&h.ops)
}

func assertFilterLayout(t *testing.T, h *harness, bar *FilterBarState, props FilterBarProps, wantChanged bool, wantQuery string) {
	t.Helper()
	h.frameSize(t, 700, 120)
	h.env.TrackInput(&h.gtx)
	_, res, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatalf("FilterBar layout: %v", err)
	}
	h.env.FrameEnd(&h.gtx)
	if res.Changed != wantChanged || res.State.Query != wantQuery {
		t.Fatalf("FilterBar result = %+v, want (changed=%v query=%q)", res, wantChanged, wantQuery)
	}
	h.router.Frame(&h.ops)
}

func runFilterBarFrame(t *testing.T, h *harness, bar *FilterBarState, props FilterBarProps, after func()) FilterBarResult {
	t.Helper()
	h.frameSize(t, 600, 420)
	h.env.TrackInput(&h.gtx)
	_, res, err := bar.Layout(h.env, &h.gtx, props)
	if err != nil {
		t.Fatal(err)
	}
	if after != nil {
		after()
	}
	h.env.FrameEnd(&h.gtx)
	h.router.Frame(&h.ops)
	return res
}

func openFilterBarPopoverViaKeyboard(t *testing.T, h *harness, bar *FilterBarState, props FilterBarProps) {
	t.Helper()
	runFilterBarFrame(t, h, bar, props, func() {
		h.gtx.Execute(key.FocusCmd{Tag: bar.FiltersTag()})
	})
	h.router.Queue(
		key.Event{Name: key.NameReturn, State: key.Press},
		key.Event{Name: key.NameReturn, State: key.Release},
	)
	runFilterBarFrame(t, h, bar, props, nil)
	if !bar.PopoverOpen() {
		t.Fatal("expected Filters popover to open")
	}
}

func TestFilterBarPopoverSelectAndActiveCount(t *testing.T) {
	t.Parallel()
	if got := filterButtonProps(0, false).Text; got != "Filters" {
		t.Fatalf("label(0) = %q, want %q", got, "Filters")
	}
	if got := filterButtonProps(2, false).Text; got != "Filters · 2" {
		t.Fatalf("label(2) = %q, want %q", got, "Filters · 2")
	}

	h := newHarness(t)
	h.env.ReducedMotion = true
	bar := NewFilterBarState()
	props := FilterBarProps{
		Filters: []FilterSelect{{
			ID: "author", Placeholder: "Author",
			Options: []SelectOption{{ID: "user", Label: "User"}, {ID: "agent", Label: "Agent"}},
		}},
	}

	openFilterBarPopoverViaKeyboard(t, h, bar, props)
	runFilterBarFrame(t, h, bar, props, func() {
		h.gtx.Execute(key.FocusCmd{Tag: bar.SelectTag(0)})
	})

	h.router.Queue(key.Event{Name: key.NameDownArrow, State: key.Press})
	runFilterBarFrame(t, h, bar, props, nil)
	if !bar.selects[0].IsOpen() {
		t.Fatal("expected Select dropdown inside popover to open on Down arrow")
	}

	h.router.Queue(
		key.Event{Name: key.NameReturn, State: key.Press},
		key.Event{Name: key.NameReturn, State: key.Release},
	)
	res := runFilterBarFrame(t, h, bar, props, nil)
	if !res.Changed || res.State.Selected["author"] != "user" {
		t.Fatalf("expected author=user selection, got %+v", res)
	}
	if !bar.PopoverOpen() {
		t.Fatal("expected Filters popover to stay open after selecting a filter option")
	}

	h.router.Queue(
		key.Event{Name: key.NameEscape, State: key.Press},
		key.Event{Name: key.NameEscape, State: key.Release},
	)
	runFilterBarFrame(t, h, bar, props, nil)
	if bar.PopoverOpen() {
		t.Fatal("expected Filters popover to close on Escape")
	}
	_ = image.Point{}
	_ = pointer.Press
}

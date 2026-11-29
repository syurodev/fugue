package kit

import (
	"testing"
	"time"

	"gioui.org/f32"
	"gioui.org/io/key"
	"gioui.org/io/pointer"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

func TestComposerChipInteractiveClickAndKeyboard(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipState()
	props := ComposerChipProps{
		Icon:         IconCPU,
		Label:        "Claude: sonnet",
		TrailingIcon: IconChevronsUpDown,
	}

	var dims layout.Dimensions
	runFrame(t, h, func(gtx *layout.Context) {
		dims = st.Measure(h.env, gtx, &props)
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout chip: %v", err)
		}
	})
	if dims.Size.Y < h.gtx.Dp(theme.HitMin) || dims.Size.X < h.gtx.Dp(theme.HitMin) {
		t.Fatalf("chip size %v below HitMin %d", dims.Size, h.gtx.Dp(theme.HitMin))
	}

	// Pointer click triggers activation.
	h.click(float32(dims.Size.X/2), float32(dims.Size.Y/2))
	var clicked bool
	runFrame(t, h, func(gtx *layout.Context) {
		var err error
		clicked, err = st.Layout(h.env, gtx, &props)
		if err != nil {
			t.Fatalf("layout chip after click: %v", err)
		}
	})
	if !clicked {
		t.Fatal("expected pointer click to activate interactive ComposerChip")
	}

	// Keyboard Enter activates when focused.
	runFrame(t, h, func(gtx *layout.Context) {
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout chip for focus: %v", err)
		}
		gtx.Execute(key.FocusCmd{Tag: st.Tag()})
	})

	h.router.Queue(key.Event{Name: key.NameReturn, State: key.Press})
	h.router.Queue(key.Event{Name: key.NameReturn, State: key.Release})
	runFrame(t, h, func(gtx *layout.Context) {
		var err error
		clicked, err = st.Layout(h.env, gtx, &props)
		if err != nil {
			t.Fatalf("layout chip on Return: %v", err)
		}
	})
	if !clicked {
		t.Fatal("expected Return to activate focused ComposerChip")
	}
}

func TestComposerChipDisabledIgnoresClick(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipState()
	props := ComposerChipProps{
		Icon:     IconCPU,
		Label:    "Claude",
		Disabled: true,
	}

	var dims layout.Dimensions
	runFrame(t, h, func(gtx *layout.Context) {
		dims = st.Measure(h.env, gtx, &props)
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout disabled chip: %v", err)
		}
	})

	h.click(float32(dims.Size.X/2), float32(dims.Size.Y/2))
	var clicked bool
	runFrame(t, h, func(gtx *layout.Context) {
		var err error
		clicked, err = st.Layout(h.env, gtx, &props)
		if err != nil {
			t.Fatalf("layout disabled chip after click: %v", err)
		}
	})
	if clicked {
		t.Fatal("disabled ComposerChip must not report click")
	}
}

func TestComposerChipReadOnlyIgnoresClickAndShowsTooltipOnHover(t *testing.T) {
	t.Parallel()
	h := newHarness(t)
	st := NewComposerChipState()
	const tip = "Fixed for this session — start a new session to change it"
	props := ComposerChipProps{
		Icon:     IconCPU,
		Label:    "Claude: opus",
		ReadOnly: true,
		Tooltip:  tip,
	}

	var dims layout.Dimensions
	runFrame(t, h, func(gtx *layout.Context) {
		dims = st.Measure(h.env, gtx, &props)
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout readonly chip: %v", err)
		}
	})

	// Clicking a ReadOnly chip never activates it.
	h.click(float32(dims.Size.X/2), float32(dims.Size.Y/2))
	var clicked bool
	runFrame(t, h, func(gtx *layout.Context) {
		var err error
		clicked, err = st.Layout(h.env, gtx, &props)
		if err != nil {
			t.Fatalf("layout readonly chip after click: %v", err)
		}
	})
	if clicked {
		t.Fatal("ReadOnly ComposerChip must not report click")
	}

	// Hovering for 500 ms opens the tooltip.
	pos := f32.Pt(float32(dims.Size.X/2), float32(dims.Size.Y/2))
	h.router.Queue(pointer.Event{Kind: pointer.Move, Position: pos})
	runFrame(t, h, func(gtx *layout.Context) {
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout readonly chip on hover start: %v", err)
		}
	})

	h.now = h.now.Add(500 * time.Millisecond)
	runFrame(t, h, func(gtx *layout.Context) {
		if _, err := st.Layout(h.env, gtx, &props); err != nil {
			t.Fatalf("layout readonly chip after 500ms: %v", err)
		}
	})

	if got := h.env.TooltipText(); got != tip {
		t.Fatalf("TooltipText = %q, want %q", got, tip)
	}
}

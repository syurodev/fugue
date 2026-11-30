package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"
	"gioui.org/unit"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const composerChipShotHeight = 190

func trailingFor(readOnly bool) IconName {
	if readOnly {
		return ""
	}
	return IconChevronsUpDown
}

func renderComposerChipShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	h := newHarness(t)
	th := theme.Dark(h.env.Sh)
	if spec.light {
		th = theme.Light(h.env.Sh)
	}
	h.env.Th = &th
	h.env.UIScale = spec.uiScale
	h.env.ReducedMotion = true

	size := image.Pt(kitShotWidth, composerChipShotHeight)
	rows := composerChipShotRows()
	states := make([]*ComposerChipRowState, len(rows))
	for i := range states {
		states[i] = NewComposerChipRowState()
	}

	for range 3 {
		h.frameSize(t, size.X, size.Y)
		h.env.TrackInput(&h.gtx)
		paint.Fill(h.gtx.Ops, th.Chrome().CanvasBg)
		pad := h.gtx.Dp(theme.SpaceMD)
		y := pad
		for i := range rows {
			h.env.Offset(&h.gtx, image.Pt(pad, y), func(gtx *layout.Context) {
				g := *gtx
				g.Constraints.Max.X = h.gtx.Dp(unit.Dp(rows[i].width))
				_, err := states[i].Layout(h.env, &g, &ComposerChipRowProps{Items: rows[i].items, FadeTo: th.Chrome().CanvasBg})
				if err != nil {
					t.Fatalf("ComposerChipRow shot layout: %v", err)
				}
			})
			y += h.gtx.Dp(theme.ControlXS) + pad
		}
		h.env.FrameEnd(&h.gtx)
		if err := win.Frame(&h.ops); err != nil {
			t.Fatalf("render composerchip shot %s: %v", spec.name, err)
		}
		h.router.Frame(&h.ops)
	}
	img := image.NewRGBA(image.Rectangle{Max: size})
	if err := win.Screenshot(img); err != nil {
		t.Fatalf("screenshot %s: %v", spec.name, err)
	}
	return img
}

func TestComposerChipShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "composerchip", composerChipShotHeight, renderComposerChipShot)
}

type composerChipShotRow struct {
	width int
	items []ComposerChipItem
}

// composerChipShotRows are the rows of the shot: fitting, shrunk, clipped
// under the fade, and read-only.
func composerChipShotRows() []composerChipShotRow {
	model := func(ro bool) ComposerChipItem {
		return ComposerChipItem{State: NewComposerChipState(), Shrink: true, Props: ComposerChipProps{
			Icon: IconCPU, Label: "claude-sonnet-4-5", Suffix: "· high", ReadOnly: ro,
			TrailingIcon: trailingFor(ro),
		}}
	}
	where := func(ro bool) ComposerChipItem {
		return ComposerChipItem{State: NewComposerChipState(), Props: ComposerChipProps{
			Icon: IconAppWindow, Prefix: "fsap ›", Label: "api", ReadOnly: ro, TrailingIcon: trailingFor(ro),
		}}
	}
	return []composerChipShotRow{
		{560, []ComposerChipItem{model(false), where(false)}},
		{300, []ComposerChipItem{model(false), where(false)}},
		{210, []ComposerChipItem{model(false), where(false)}},
		{560, []ComposerChipItem{model(true), where(true)}},
	}
}

package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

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

	size := image.Pt(kitShotWidth, 80)
	items := []ComposerChipItem{
		{
			State: NewComposerChipState(),
			Props: ComposerChipProps{Icon: IconCPU, Label: "Claude: sonnet", TrailingIcon: IconChevronsUpDown},
		},
		{
			State: NewComposerChipState(),
			Props: ComposerChipProps{Label: "Effort: high", TrailingIcon: IconChevronsUpDown, Active: true},
		},
		{
			State: NewComposerChipState(),
			Props: ComposerChipProps{Icon: IconFolder, Label: "api", Disabled: true},
		},
		{
			State: NewComposerChipState(),
			Props: ComposerChipProps{Icon: IconCPU, Label: "Claude: opus", ReadOnly: true},
		},
	}

	for range 3 {
		h.frameSize(t, size.X, size.Y)
		h.env.TrackInput(&h.gtx)
		paint.Fill(h.gtx.Ops, th.Chrome().CanvasBg)
		pad := h.gtx.Dp(theme.SpaceMD)
		h.env.Offset(&h.gtx, image.Pt(pad, pad), func(gtx *layout.Context) {
			g := *gtx
			g.Constraints.Max.X = max(0, g.Constraints.Max.X-2*pad)
			g.Constraints.Max.Y = max(0, g.Constraints.Max.Y-2*pad)
			if _, err := ComposerChipRow(h.env, &g, items); err != nil {
				t.Fatalf("ComposerChipRow shot layout: %v", err)
			}
		})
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
	verifyKitShotSet(t, "composerchip", 80, renderComposerChipShot)
}

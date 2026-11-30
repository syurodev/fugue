package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const iconButtonRoundShotHeight = 64

func iconButtonRoundCases() []IconButtonProps {
	r := IconButtonPrimaryRound
	return []IconButtonProps{
		{Icon: IconArrowUp, Label: labelSendForTest, Variant: r, Disabled: true},
		{Icon: IconArrowUp, Label: labelSendForTest, Variant: r},
		{Icon: IconArrowUp, Label: "Starting session", Variant: r, Busy: true},
		{Icon: IconSquare, Label: "Stop", Variant: r, IconFilled: true},
		{Icon: IconChevronRight, Label: "Show more options", Variant: IconButtonSecondary, Size: SizeXS, Round: true},
	}
}

func renderIconButtonRoundShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	h := newHarness(t)
	th := theme.Dark(h.env.Sh)
	if spec.light {
		th = theme.Light(h.env.Sh)
	}
	h.env.Th = &th
	h.env.UIScale = spec.uiScale
	h.env.ReducedMotion = true
	cases := iconButtonRoundCases()
	states := make([]*IconButtonState, len(cases))
	for i := range states {
		states[i] = NewIconButtonState()
	}
	size := image.Pt(kitShotWidth, iconButtonRoundShotHeight)
	for range 3 {
		h.frameSize(t, size.X, size.Y)
		h.env.TrackInput(&h.gtx)
		paint.Fill(h.gtx.Ops, th.Chrome().CanvasBg)
		pad := h.gtx.Dp(theme.SpaceLG)
		x := pad
		for i := range cases {
			h.env.Offset(&h.gtx, image.Pt(x, pad), func(gtx *layout.Context) {
				if _, err := states[i].Layout(h.env, gtx, &cases[i]); err != nil {
					t.Fatalf("IconButton round shot layout: %v", err)
				}
			})
			x += states[i].Measure(h.env, &h.gtx, &cases[i]).Size.X + pad
		}
		h.env.FrameEnd(&h.gtx)
		if err := win.Frame(&h.ops); err != nil {
			t.Fatalf("render iconbuttonround shot %s: %v", spec.name, err)
		}
		h.router.Frame(&h.ops)
	}
	img := image.NewRGBA(image.Rectangle{Max: size})
	if err := win.Screenshot(img); err != nil {
		t.Fatalf("screenshot %s: %v", spec.name, err)
	}
	return img
}

func TestIconButtonRoundShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "iconbuttonround", iconButtonRoundShotHeight, renderIconButtonRoundShot)
}

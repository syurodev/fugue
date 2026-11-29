package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

func renderCompareViewShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	h := newHarness(t)
	th := theme.Dark(h.env.Sh)
	if spec.light {
		th = theme.Light(h.env.Sh)
	}
	h.env.Th = &th
	h.env.UIScale = spec.uiScale
	size := image.Pt(640, 320)
	h.frameSize(t, size.X, size.Y)
	paint.Fill(h.gtx.Ops, th.Chrome().CanvasBg)

	cv := NewCompareViewState()
	props := CompareViewProps{
		LeftTitle:  testCompareLeft,
		RightTitle: testCompareRight,
		Rows: []CompareRow{
			{Name: testKindLabel, Left: testKindDecision, Right: testKindDecision, Changed: false},
			{Name: testCompareSummary, Left: "Use Argon2id for vault sealing", Right: "Use Argon2id (64 MiB) for vault sealing", Changed: true},
			{Name: "Body", Left: "Vault key derivation uses host defaults.", Right: "Vault key derivation uses 64 MiB memory and 3 iterations.", Changed: true},
		},
	}
	layout.UniformInset(theme.SpaceMD).Layout(h.gtx, func(gtx layout.Context) layout.Dimensions {
		d, err := cv.Layout(h.env, &gtx, props)
		if err != nil {
			t.Fatalf("CompareView shot layout: %v", err)
		}
		return d
	})
	if err := win.Frame(&h.ops); err != nil {
		t.Fatalf("render compareview shot %s: %v", spec.name, err)
	}
	img := image.NewRGBA(image.Rectangle{Max: size})
	if err := win.Screenshot(img); err != nil {
		t.Fatalf("screenshot %s: %v", spec.name, err)
	}
	return img
}

func TestCompareViewShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "compareview", 640, 320, renderCompareViewShot)
}

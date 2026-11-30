package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/glwin"
	"github.com/syurodev/fugue/ui/internal/shottest"
	"github.com/syurodev/fugue/ui/internal/theme"
)

type kitShotSpec struct {
	name    string
	light   bool
	uiScale float32
}

const (
	testShotScale100 = "ui100"
	testShotScale125 = "ui125"
	testKindDecision = "decision"
)

func kitShotSpecs(prefix string) []kitShotSpec {
	specs := make([]kitShotSpec, 0, 4)
	for _, sc := range []struct {
		label string
		scale float32
	}{{testShotScale100, 1.0}, {testShotScale125, 1.25}} {
		for _, mode := range []struct {
			label string
			light bool
		}{{modeLight, true}, {modeDark, false}} {
			specs = append(specs, kitShotSpec{
				name:    prefix + "-" + mode.label + "-" + sc.label,
				light:   mode.light,
				uiScale: sc.scale,
			})
		}
	}
	return specs
}

const kitShotWidth = 640

func verifyKitShotSet(t *testing.T, prefix string, height int, render func(*testing.T, *headless.Window, kitShotSpec) *image.RGBA) {
	t.Helper()
	win, err := glwin.Open(kitShotWidth, height)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	rendered := map[string]*image.RGBA{}
	for _, spec := range kitShotSpecs(prefix) {
		img := render(t, win, spec)
		if isUniformImage(img) {
			t.Fatalf("shot %s rendered uniform image", spec.name)
		}
		shottest.Compare(t, spec.name, img)
		rendered[spec.name] = img
	}
	if imagesEqual(rendered[prefix+"-"+modeLight+"-"+testShotScale100], rendered[prefix+"-"+modeDark+"-"+testShotScale100]) {
		t.Fatalf("%s light and dark shots are identical", prefix)
	}
	if imagesEqual(rendered[prefix+"-"+modeLight+"-"+testShotScale100], rendered[prefix+"-"+modeLight+"-"+testShotScale125]) {
		t.Fatalf("%s shots at %s and %s must differ", prefix, testShotScale100, testShotScale125)
	}
}

func renderFilterBarShotWithSize(t *testing.T, win *headless.Window, spec kitShotSpec, size image.Point, openPopover bool) *image.RGBA {
	t.Helper()
	h := newHarness(t)
	th := theme.Dark(h.env.Sh)
	if spec.light {
		th = theme.Light(h.env.Sh)
	}
	h.env.Th = &th
	h.env.UIScale = spec.uiScale
	h.env.ReducedMotion = true

	bar := NewFilterBarState()
	bar.SetQuery("auth")
	if openPopover {
		bar.OpenPopover()
	}
	props := FilterBarProps{
		SearchPlaceholder: "Search memory…",
		Filters: []FilterSelect{
			{ID: "kind", Placeholder: testKindLabel, Selected: testKindFact, Options: []SelectOption{{ID: testKindFact, Label: "Fact"}, {ID: testKindDecision, Label: "Decision"}}},
			{ID: "verified", Placeholder: "Verified", Options: []SelectOption{{ID: "unverified", Label: "Unverified"}}},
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
			if _, _, err := bar.Layout(h.env, &g, props); err != nil {
				t.Fatalf("FilterBar shot layout: %v", err)
			}
		})
		h.env.FrameEnd(&h.gtx)
		if err := win.Frame(&h.ops); err != nil {
			t.Fatalf("render filterbar shot %s: %v", spec.name, err)
		}
		h.router.Frame(&h.ops)
	}
	img := image.NewRGBA(image.Rectangle{Max: size})
	if err := win.Screenshot(img); err != nil {
		t.Fatalf("screenshot %s: %v", spec.name, err)
	}
	return img
}

func renderFilterBarShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	return renderFilterBarShotWithSize(t, win, spec, image.Pt(640, 120), false)
}

func renderFilterBarPopoverShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	return renderFilterBarShotWithSize(t, win, spec, image.Pt(640, 360), true)
}

func TestFilterBarShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "filterbar", 120, renderFilterBarShot)
}

func TestFilterBarPopoverShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "filterbar-popover", 360, renderFilterBarPopoverShot)
}

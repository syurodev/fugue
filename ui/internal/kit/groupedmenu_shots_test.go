package kit

import (
	"image"
	"testing"

	"gioui.org/gpu/headless"
	"gioui.org/layout"
	"gioui.org/op/paint"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const groupedMenuShotHeight = 520

func groupedMenuShotGroups() []GroupedMenuGroup {
	one := gmItems(gmOne, 10)
	one[2].Checked = true
	return []GroupedMenuGroup{
		{ID: gmOne, Title: "Vendor one", Icon: IconCPU, Items: one, Busy: true, BusyLabel: "Refreshing…"},
		{ID: "two", Title: "Vendor two", Icon: IconCPU, Note: "Signed out"},
		{ID: gmCustom, Pinned: true, Items: []GroupedMenuItem{{ID: gmCustom, Label: "Custom model…"}}},
	}
}

func renderGroupedMenuShot(t *testing.T, win *headless.Window, spec kitShotSpec) *image.RGBA {
	t.Helper()
	h := newHarness(t)
	th := theme.Dark(h.env.Sh)
	if spec.light {
		th = theme.Light(h.env.Sh)
	}
	h.env.Th = &th
	h.env.UIScale = spec.uiScale
	h.env.ReducedMotion = true
	size := image.Pt(kitShotWidth, groupedMenuShotHeight)
	st := NewGroupedMenuState()
	st.Open()
	props := &GroupedMenuProps{
		Title: gmTitle, Width: 320, Placeholder: "Search models", MoreLabel: "More models",
		Groups: groupedMenuShotGroups(), Inline: true,
	}
	for range 3 {
		h.frameSize(t, size.X, size.Y)
		h.env.TrackInput(&h.gtx)
		paint.Fill(h.gtx.Ops, th.Chrome().CanvasBg)
		pad := h.gtx.Dp(theme.SpaceMD)
		h.env.Offset(&h.gtx, image.Pt(pad, pad), func(gtx *layout.Context) {
			if _, err := st.Layout(h.env, gtx, props); err != nil {
				t.Fatalf("GroupedMenu shot layout: %v", err)
			}
		})
		h.env.FrameEnd(&h.gtx)
		if err := win.Frame(&h.ops); err != nil {
			t.Fatalf("render groupedmenu shot %s: %v", spec.name, err)
		}
		h.router.Frame(&h.ops)
	}
	img := image.NewRGBA(image.Rectangle{Max: size})
	if err := win.Screenshot(img); err != nil {
		t.Fatalf("screenshot %s: %v", spec.name, err)
	}
	return img
}

func TestGroupedMenuShotsRender(t *testing.T) {
	t.Parallel()
	verifyKitShotSet(t, "groupedmenu", groupedMenuShotHeight, renderGroupedMenuShot)
}

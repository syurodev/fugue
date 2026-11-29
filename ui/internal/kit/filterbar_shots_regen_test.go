//go:build regenerate

package kit

import (
	"bytes"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"testing"

	"gioui.org/gpu/headless"

	"github.com/syurodev/fugue/ui/internal/glwin"
)

func regenKitShotSet(t *testing.T, prefix string, width, height int, render func(*testing.T, *headless.Window, kitShotSpec) *image.RGBA) {
	t.Helper()
	win, err := glwin.Open(width, height)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	outDir := filepath.Join("testdata", "shots")
	if err := os.MkdirAll(outDir, 0o750); err != nil {
		t.Fatalf("create shots dir: %v", err)
	}
	for _, spec := range kitShotSpecs(prefix) {
		img := render(t, win, spec)
		var buf bytes.Buffer
		if err := png.Encode(&buf, img); err != nil {
			t.Fatalf("encode %s: %v", spec.name, err)
		}
		path := filepath.Join(outDir, spec.name+".png")
		if err := os.WriteFile(path, buf.Bytes(), 0o600); err != nil {
			t.Fatalf("write %s: %v", path, err)
		}
	}
}

// TestRegenerateFilterBarShots writes FilterBar golden shots (light and dark
// at ui100 and ui125) under testdata/shots on Linux Mesa llvmpipe.
func TestRegenerateFilterBarShots(t *testing.T) {
	t.Parallel()
	regenKitShotSet(t, "filterbar", 640, 120, renderFilterBarShot)
	regenKitShotSet(t, "filterbar-popover", 640, 360, renderFilterBarPopoverShot)
}

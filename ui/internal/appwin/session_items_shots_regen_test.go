//go:build regenerate

package appwin

import (
	"bytes"
	"image"
	"image/png"
	"os"
	"path/filepath"
	"testing"

	"github.com/syurodev/fugue/ui/internal/glwin"
)

// TestRegenerateSessionItemShots writes the FUG-131 session-with-items
// screenshots under testdata/shots:
//
//	go test -race -tags regenerate ./internal/appwin -run TestRegenerateSessionItemShots
func TestRegenerateSessionItemShots(t *testing.T) {
	t.Parallel()
	win, err := glwin.Open(shotWindowW, shotWindowH)
	if err != nil {
		t.Fatalf("open headless window: %v", err)
	}
	outDir := filepath.Join("testdata", "shots")
	if err := os.MkdirAll(outDir, 0o750); err != nil {
		t.Fatalf("create shots dir: %v", err)
	}
	for _, spec := range sessionItemShotSpecs() {
		env := newAccountsTestEnv(t, spec.light, spec.uiScale)
		sc := buildSessionItemShotScreens(t, spec.scene)
		sc.osAppearance = newShotAppearanceSource(spec.light)
		img := renderShotFrames(t, win, env, sc, image.Pt(shotWindowW, shotWindowH), spec.name)
		var buf bytes.Buffer
		if err := png.Encode(&buf, img); err != nil {
			t.Fatalf("encode %s: %v", spec.name, err)
		}
		if err := os.WriteFile(filepath.Join(outDir, spec.name+".png"), buf.Bytes(), 0o600); err != nil {
			t.Fatalf("write %s: %v", spec.name, err)
		}
	}
}

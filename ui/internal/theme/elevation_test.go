package theme_test

import (
	"testing"

	"github.com/syurodev/fugue/ui/internal/theme"
)

// TestElevationFloatIsTheMeasuredStack pins the one shadow token of §3.6:
// four layers, each 3 dp wider and 1 dp further down than the last,
// fading from 10% to 2%. The spike measured this stack at a p50 of
// 0.64 ms per frame; a change here re-costs every floating surface.
func TestElevationFloatIsTheMeasuredStack(t *testing.T) {
	t.Parallel()
	layers := theme.ElevationFloat()
	want := []theme.ElevationLayer{
		{Grow: 1, Sag: 1, Alpha: 0.045},
		{Grow: 3, Sag: 3, Alpha: 0.035},
		{Grow: 6, Sag: 5, Alpha: 0.025},
		{Grow: 10, Sag: 8, Alpha: 0.015},
	}
	if len(layers) != len(want) {
		t.Fatalf("elevation.float has %d layers, want %d", len(layers), len(want))
	}
	for i, l := range layers {
		if l != want[i] {
			t.Errorf("layer %d = %+v, want %+v", i, l, want[i])
		}
	}
}

//go:build regenerate

package kit

import "testing"

// TestRegenerateGroupedMenuShots writes the GroupedMenu golden shots (light
// and dark at ui100 and ui125) under testdata/shots on Linux Mesa llvmpipe.
func TestRegenerateGroupedMenuShots(t *testing.T) {
	t.Parallel()
	regenKitShotSet(t, "groupedmenu", 640, groupedMenuShotHeight, renderGroupedMenuShot)
}

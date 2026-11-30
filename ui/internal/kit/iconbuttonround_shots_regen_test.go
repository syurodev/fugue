//go:build regenerate

package kit

import "testing"

// TestRegenerateIconButtonRoundShots writes the primary round IconButton
// golden shots (light and dark at ui100 and ui125) under testdata/shots.
func TestRegenerateIconButtonRoundShots(t *testing.T) {
	t.Parallel()
	regenKitShotSet(t, "iconbuttonround", 640, iconButtonRoundShotHeight, renderIconButtonRoundShot)
}

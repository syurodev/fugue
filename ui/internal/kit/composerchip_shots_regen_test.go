//go:build regenerate

package kit

import "testing"

// TestRegenerateComposerChipShots writes ComposerChip golden shots (light and
// dark at ui100 and ui125) under testdata/shots on Linux Mesa llvmpipe.
func TestRegenerateComposerChipShots(t *testing.T) {
	t.Parallel()
	regenKitShotSet(t, "composerchip", 640, composerChipShotHeight, renderComposerChipShot)
}

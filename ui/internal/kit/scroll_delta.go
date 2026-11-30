package kit

import (
	"math"
	"time"

	"gioui.org/io/pointer"
	"gioui.org/layout"

	"github.com/syurodev/fugue/ui/internal/theme"
)

const (
	// gioWheelNotch is the per-notch scroll delta emitted by Gio's X11
	// backend (scrollScale = 10) and macOS discrete mouse wheel
	// (!hasPreciseScrollingDeltas multiplies row/column deltas by 10).
	gioWheelNotch = 10

	// scrollWheelLines is the number of body lines scrolled per discrete mouse
	// wheel notch.
	scrollWheelLines = 3

	// scrollTrackpadWindow keeps an exact 10.0 px delta inside an active
	// continuous trackpad gesture 1:1 instead of mistaking it for a wheel notch.
	scrollTrackpadWindow = 80 * time.Millisecond
)

// ScrollWheelStep returns the pixel step for one discrete mouse wheel notch
// under gtx's current metric.
func ScrollWheelStep(gtx *layout.Context) int {
	return max(scrollWheelLines*gtx.Sp(theme.TypeBody().Line), 1)
}

type scrollAccum struct {
	rem          float32
	streamUntil  time.Duration
	inFracStream bool
}

func (a *scrollAccum) reset() {
	a.rem = 0
	a.streamUntil = 0
	a.inFracStream = false
}

func (a *scrollAccum) inStream(t time.Duration) bool {
	if t > 0 {
		return t <= a.streamUntil
	}
	return a.inFracStream
}

// step converts a Gio pointer.Scroll event into an integer pixel delta.
// Continuous trackpad deltas follow 1:1 with subpixel accumulation; discrete
// mouse wheel notches (±10 or ±10*PxPerDp outside an active trackpad stream)
// move by ScrollWheelStep(gtx).
func (a *scrollAccum) step(gtx *layout.Context, pe pointer.Event, axis layout.Axis) int {
	raw, cross := pe.Scroll.Y, pe.Scroll.X
	if axis == layout.Horizontal {
		raw, cross = pe.Scroll.X, pe.Scroll.Y
	}
	if raw == 0 {
		return 0
	}
	absRaw := float32(math.Abs(float64(raw)))
	notchDp := float32(gioWheelNotch) * gtx.Metric.PxPerDp
	if cross == 0 && (absRaw == gioWheelNotch || absRaw == notchDp) && !a.inStream(pe.Time) {
		a.reset()
		step := ScrollWheelStep(gtx)
		if raw < 0 {
			return -step
		}
		return step
	}
	if pe.Time > 0 {
		a.streamUntil = pe.Time + scrollTrackpadWindow
	}
	if raw != float32(int(raw)) {
		a.inFracStream = true
	}
	if a.rem != 0 && (a.rem > 0) != (raw > 0) {
		a.rem = 0
	}
	a.rem += raw
	delta := int(a.rem)
	a.rem -= float32(delta)
	return delta
}

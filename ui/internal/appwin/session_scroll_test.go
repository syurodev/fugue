package appwin

import (
	"image"
	"testing"
	"time"

	"gioui.org/f32"
	"gioui.org/io/input"
	"gioui.org/io/pointer"
	"gioui.org/layout"
	"gioui.org/op"
	"gioui.org/unit"

	"github.com/syurodev/fugue/ui/internal/kit"
)

type sessionFrames struct {
	t      *testing.T
	env    *kit.Env
	sc     *screens
	router input.Router
	ops    op.Ops
	size   image.Point
	now    time.Time
}

func (f *sessionFrames) frame() {
	f.ops.Reset()
	gtx := layout.Context{
		Ops: &f.ops, Metric: f.env.Metric(unit.Metric{PxPerDp: 1, PxPerSp: 1}), Constraints: layout.Exact(f.size),
		Source: f.router.Source(), Now: f.now,
	}
	f.env.Begin(f.now)
	f.env.TrackInput(&gtx)
	drawWindow(&gtx, f.env, f.sc)
	f.env.FrameEnd(&gtx)
	f.router.Frame(&f.ops)
	f.now = f.now.Add(time.Second / 60)
}

func (f *sessionFrames) wheel(at image.Point, dy float32) {
	f.router.Queue(pointer.Event{
		Kind: pointer.Scroll, Source: pointer.Mouse,
		Position: f32.Pt(float32(at.X), float32(at.Y)), Scroll: f32.Pt(0, dy),
	})
	for range 3 {
		f.frame()
	}
}

// TestMainSlotSessionKeepsRowsWhileScrolling pins FUG-131: a session with
// items in the main slot keeps drawing rows after the reader scrolls, and the
// "Latest" pill sits centered above the transcript's bottom edge.
func TestMainSlotSessionKeepsRowsWhileScrolling(t *testing.T) {
	t.Parallel()
	env := newAccountsTestEnv(t, true, 1.0)
	f := &sessionFrames{t: t, env: env, sc: buildSessionScrollScreens(t), size: image.Pt(1280, 800), now: time.Unix(1_700_000_000, 0)}
	for range 3 {
		f.frame()
	}
	view := f.sc.viewFor(transcriptShotSess)
	for _, dy := range []float32{-300, -300, 150, -900, 400} {
		f.wheel(image.Pt(640, 300), dy)
		if view.Rendered() == 0 {
			t.Fatalf("after wheel %v no rows were drawn (offset %d)", dy, view.Offset())
		}
		if !view.LatestShown() {
			continue
		}
		r := view.LatestRect()
		if r.Dx() > 200 || r.Dy() > 100 {
			t.Fatalf("after wheel %v the Latest pill is %dx%d, want a small pill (rect %v)", dy, r.Dx(), r.Dy(), r)
		}
		if cx := (r.Min.X + r.Max.X) / 2; cx < 400 {
			t.Fatalf("after wheel %v Latest is drawn at the left edge: %v", dy, r)
		}
	}
	if !view.LatestShown() {
		t.Fatal("Latest never showed")
	}
}

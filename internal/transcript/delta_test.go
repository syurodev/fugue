package transcript

import (
	"context"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
)

type deltaSink struct {
	mu     sync.Mutex
	events []Delta
	clock  *clock.Fake
	times  []time.Time
}

func (s *deltaSink) Publish(_ context.Context, d *Delta) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.events = append(s.events, *d)
	s.times = append(s.times, s.clock.Now())
}

func (s *deltaSink) snapshot() []Delta {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]Delta(nil), s.events...)
}

func awaitDelta(t *testing.T, c *clock.Fake, sink *deltaSink, count int) {
	t.Helper()
	testutil.Spin(t, "the delta to be published", func() bool {
		if len(sink.snapshot()) >= count {
			return true
		}
		if c.Pending() > 0 {
			c.Advance(time.Second/30 + 1)
		}
		return false
	})
}

func TestDeltaCoalescerCapsAt30PerSecondAndKeepsLatest(t *testing.T) {
	t.Parallel()
	c := clock.NewFake(time.Time{})
	sink := &deltaSink{clock: c}
	d := NewDeltaCoalescer(t.Context(), c, sink, maskingRedactor{})
	d.Update("one", 0, ViewText, AssistantMessage, "first")
	awaitDelta(t, c, sink, 1)
	d.Update("one", 0, ViewText, AssistantMessage, "old")
	d.Update("one", 0, ViewText, Reasoning, "latest")
	awaitDelta(t, c, sink, 2)
	if got := sink.snapshot()[1]; got.View.Text != "latest" || got.Kind != Reasoning {
		t.Fatalf("latest delta = %+v", got)
	}
	for i := range 31 {
		d.Update(strconv.Itoa(i), 0, ViewText, AssistantMessage, "value")
	}
	for i := 3; i <= 33; i++ {
		awaitDelta(t, c, sink, i)
	}
	sink.mu.Lock()
	elapsed := sink.times[30].Sub(sink.times[0])
	sink.mu.Unlock()
	if elapsed < time.Second {
		t.Fatal("more than 30 publishes within a second")
	}

	if err := d.Close(); err != nil {
		t.Fatal(err)
	}
}

func TestDeltaCoalescerPublishesRedactedViewsAndFlushesOnClose(t *testing.T) {
	t.Parallel()
	c := clock.NewFake(time.Time{})
	sink := &deltaSink{clock: c}
	d := NewDeltaCoalescer(t.Context(), c, sink, maskingRedactor{})
	d.Update("one", 0, ViewText, AssistantMessage, strings.Repeat("x", 65530)+"cross-")
	awaitDelta(t, c, sink, 1)
	d.Update("one", 0, ViewText, AssistantMessage, strings.Repeat("x", 65530)+"cross-secret")
	closer := supervise.Go(t.Context(), "close transcript test", func(context.Context) error { return d.Close() })
	awaitDelta(t, c, sink, 2)
	if err := closer.Wait(); err != nil {
		t.Fatal(err)
	}
	views := sink.snapshot()
	if !strings.Contains(views[0].View.Text, "cross-") || strings.Contains(views[1].View.Text, "cross-") || !strings.Contains(views[1].View.Text, "[maske") {
		t.Fatal("second delta did not mask the completed secret")
	}
}

func TestDeltaCoalescerDropsPendingViewOnComplete(t *testing.T) {
	t.Parallel()
	c := clock.NewFake(time.Time{})
	sink := &deltaSink{clock: c}
	d := NewDeltaCoalescer(t.Context(), c, sink, maskingRedactor{})
	d.Update("other", 0, ViewText, AssistantMessage, "first")
	awaitDelta(t, c, sink, 1)
	d.Update("one", 0, ViewText, AssistantMessage, "pending")
	d.Complete("one", 1)
	d.Update("one", 0, ViewText, AssistantMessage, "stale")
	d.Update("marker", 0, ViewText, AssistantMessage, "marker")
	awaitDelta(t, c, sink, 2)
	got := sink.snapshot()
	if len(got) != 2 || got[1].ItemID != "marker" {
		t.Fatal("completed item emitted pending or stale delta")
	}
	d.Update("one", 1, ViewText, AssistantMessage, "fresh")
	awaitDelta(t, c, sink, 3)
	got = sink.snapshot()
	if got[2].BaseRevision != 1 || got[2].View.Text != "fresh" {
		t.Fatal("current revision not published")
	}
	if err := d.Close(); err != nil {
		t.Fatal(err)
	}
}

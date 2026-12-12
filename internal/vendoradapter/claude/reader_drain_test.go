package claude

import (
	"context"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

// TestCloseSettlesStdoutWhenNobodyReadsObservations pins the FUG-279 hang. The
// reader is parked sending an observation nobody takes when Close fires; it
// must still read stdout to the end of the stream, or Stop's pipe settle waits
// for an EOF that no one observes. The clock is fake and never advanced, so
// the settle deadline cannot rescue the wait the way it does in production.
func TestCloseSettlesStdoutWhenNobodyReadsObservations(t *testing.T) {
	t.Parallel()

	ctx := t.Context()
	clk := clock.NewFake(testEpoch())
	adapter := NewAdapter(nil, WithClock(clk), WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		SessionID: "session-close-settles-stdout",
		Home:      vendor.AccountHome{ConfigDir: fakeContinuousOutputConfigDir},
	})
	if err != nil {
		t.Fatalf("Start failed: %v", err)
	}
	claudeSess := asClaudeSession(t, sess)

	// Nobody drains Observations: the CLI's endless output fills the buffer
	// and parks the reader on its send.
	testutil.Spin(t, "the observation buffer to fill and park the reader", func() bool {
		return len(claudeSess.obsCh) == cap(claudeSess.obsCh)
	})

	closed := make(chan error, 1)
	supervise.Go(ctx, "test.close_session", func(taskCtx context.Context) error {
		_, closeErr := sess.Close(taskCtx, vendor.CloseUserRequest)
		closed <- closeErr
		return nil
	})
	if closeErr := testutil.Await(t, closed); closeErr != nil {
		t.Fatalf("Close failed: %v", closeErr)
	}
}

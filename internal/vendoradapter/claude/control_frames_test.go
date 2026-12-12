package claude

// FUG-260: the echo the CLI gives an accepted answer, the CLI's own
// withdrawal of a pending request, and the control frame request ids in the
// protocol log.

import (
	"log/slog"
	"reflect"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/transcript"
	"github.com/syurodev/fugue/internal/vendor"
)

// frameSession is a session on a control-turn fake with a fake clock, the
// DEBUG log it writes, and the inbound request it relayed.
type frameSession struct {
	sess *Session
	clk  *clock.Fake
	logs *testutil.SyncBuffer
	req  vendor.ServerRequest
}

func startFrameSession(t *testing.T, configDir string) *frameSession {
	t.Helper()
	ctx := t.Context()
	clk := clock.NewFake(testEpoch())
	logs := &testutil.SyncBuffer{}
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)), WithClock(clk))
	raw, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: configDir}, SessionID: "session-test-frames",
		Logger: slog.New(slog.NewTextHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug})),
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeSession(t, ctx, raw) })
	sess := asClaudeSession(t, raw)
	if _, err := sess.Send(ctx, vendor.Input{Text: "trigger the ask"}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	fs := &frameSession{sess: sess, clk: clk, logs: logs}
	fs.req = *fs.awaitObservation(t, func(o *Observation) bool { return o.ServerRequest != nil }).ServerRequest
	return fs
}

// awaitObservation reads observations until one matches.
func (fs *frameSession) awaitObservation(t *testing.T, match func(*Observation) bool) Observation {
	t.Helper()
	for {
		// Await fails the test instead of blocking forever; a closed channel
		// yields the zero Observation.
		obs := testutil.Await(t, fs.sess.Observations())
		if reflect.DeepEqual(obs, Observation{}) {
			t.Fatal("the session ended before the expected observation")
		}
		if match(&obs) {
			return obs
		}
	}
}

func noticeWithCode(o *Observation, code string) bool {
	for i := range o.Records {
		if meta, ok := o.Records[i].Metadata.(transcript.NoticeMetadata); ok && meta.Code == code {
			return true
		}
	}
	return false
}

func (fs *frameSession) waitingForEcho(id string) bool {
	fs.sess.mu.Lock()
	defer fs.sess.mu.Unlock()
	_, ok := fs.sess.echoWaits[id]
	return ok
}

func TestUnacknowledgedAnswerWarnsAndShowsANotice(t *testing.T) {
	t.Parallel()
	fs := startFrameSession(t, fakeControlTurnConfigDir)
	if err := fs.sess.Resolve(t.Context(), vendor.ApprovalRef{ID: fs.req.RequestID}, vendor.Decision{Allow: true}); err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	// The fake never echoes: the wait's timer is armed on the fake clock
	// before Resolve returns, and its expiry is the only thing that can
	// produce the notice.
	fs.clk.Advance(answerEchoTimeout)
	obs := fs.awaitObservation(t, func(o *Observation) bool { return noticeWithCode(o, noticeCodeAnswerUnacknowledged) })
	if got := obs.Records[0].TurnID; got == "" {
		t.Fatal("the notice carries no turn, so no transcript turn would show it")
	}
	logged := fs.logs.String()
	if !strings.Contains(logged, "level=WARN") || !strings.Contains(logged, "did not acknowledge") || !strings.Contains(logged, "request_id=req-cli-1") {
		t.Fatalf("no WARN naming the request in the log:\n%s", logged)
	}
}

func TestEchoedAnswerRaisesNoNotice(t *testing.T) {
	t.Parallel()
	fs := startFrameSession(t, fakeControlEchoConfigDir)
	if err := fs.sess.Resolve(t.Context(), vendor.ApprovalRef{ID: fs.req.RequestID}, vendor.Decision{Allow: true}); err != nil {
		t.Fatalf("Resolve: %v", err)
	}
	fs.awaitObservation(t, func(o *Observation) bool {
		return o.ControlResponse != nil && o.ControlResponse.RequestID == fs.req.RequestID
	})
	testutil.Spin(t, "the echo to end the wait", func() bool { return !fs.waitingForEcho(fs.req.RequestID) })
	fs.clk.Advance(10 * answerEchoTimeout)
	if strings.Contains(fs.logs.String(), "did not acknowledge") {
		t.Fatalf("an echoed answer was reported:\n%s", fs.logs.String())
	}
}

func TestControlCancelClosesTheRequestAndLogsEveryControlFrame(t *testing.T) {
	t.Parallel()
	fs := startFrameSession(t, fakeControlCancelConfigDir)
	turn := waitForRunningTurn(t, fs.sess)
	if err := fs.sess.Interrupt(t.Context(), turn); err != nil {
		t.Fatalf("Interrupt: %v", err)
	}
	obs := fs.awaitObservation(t, func(o *Observation) bool { return o.CancelledRequestID != "" })
	if obs.CancelledRequestID != fs.req.RequestID {
		t.Fatalf("cancelled request = %q, want %q", obs.CancelledRequestID, fs.req.RequestID)
	}
	if !noticeWithCode(&obs, noticeCodeRequestCancelled) {
		t.Fatalf("the withdrawal is not shown as a notice: %+v", obs.Records)
	}
	// Nothing may be written for a request the CLI withdrew.
	err := fs.sess.Resolve(t.Context(), vendor.ApprovalRef{ID: fs.req.RequestID}, vendor.Decision{Allow: true})
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("Resolve after a cancel = %v, want failed_precondition", err)
	}
	logged := fs.logs.String()
	for _, want := range []string{
		"direction=stdout type=control_request request_id=req-cli-1",
		"direction=stdout type=control_cancel_request request_id=req-cli-1",
		"direction=stdin type=control_request request_id=req-interrupt-" + turn.ID,
	} {
		if !strings.Contains(logged, want) {
			t.Errorf("control frame log misses %q:\n%s", want, logged)
		}
	}
	if strings.Contains(logged, "rm -rf") {
		t.Errorf("a control frame log carries request content:\n%s", logged)
	}
}

func TestControlFrameIDReadsEveryFrameShape(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct{ raw, want string }{
		"control request": {`{"type":"control_request","request_id":"a","request":{"subtype":"x"}}`, "a"},
		"cancel":          {`{"type":"control_cancel_request","request_id":"b"}`, "b"},
		"answer":          {`{"type":"control_response","response":{"subtype":"success","request_id":"c","response":{"request_id":"inner"}}}`, "c"},
		"none":            {`{"type":"control_response"}`, ""},
		"garbage":         {`not json`, ""},
	} {
		if got := controlFrameID([]byte(tc.raw)); got != tc.want {
			t.Errorf("%s: controlFrameID = %q, want %q", name, got, tc.want)
		}
	}
}

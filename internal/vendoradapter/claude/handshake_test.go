package claude

// The FUG-123 handshake: the adapter writes the initialize control request at
// spawn and the session is ready on the FIRST of the matching success
// control_response or system/init (vendor-runtime §13, claude 2.1.331). An
// error answer is a typed start failure; neither inside the budget is
// vendor.ErrHandshakeTimeout, covered by TestSessionHandshakeTimeoutStopsProcess
// through the no-init fake. The init-first path (claude 2.1.319) stays covered
// by the default-fake session tests.

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

// lateInitResumeID is the session id a resumed session reports: a syntactically
// valid UUID, because the start spec validates it before spawn.
const lateInitResumeID = "01997b3e-7c1a-7dd1-b5ad-93f3c4679e10"

// startLateInitSession drives the 2.1.331-shaped fake: ready arrives through
// the initialize control_response, system/init waits for the first turn.
func startLateInitSession(t *testing.T, resumeID string) vendor.Session {
	t.Helper()
	exe := fakeClaudeExe(t)
	adapter := NewAdapter(nil, WithBinary(exe))
	spec := vendor.StartSpec{
		Cwd:             t.TempDir(),
		Home:            vendor.AccountHome{ConfigDir: fakeInitializeLateInitConfigDir},
		SessionID:       "session-test-initialize",
		ResumeSessionID: resumeID,
	}
	sess, err := adapter.Start(t.Context(), &spec)
	if err != nil {
		t.Fatalf("Start with the initialize handshake failed: %v", err)
	}
	return sess
}

// drainLateInit collects observations up to the first turn end and returns the
// late system/init, which the fake emits only after the first user message.
func drainLateInit(t *testing.T, sess vendor.Session) *Init {
	t.Helper()
	s := asClaudeSession(t, sess)
	defer closeSession(t, t.Context(), sess)
	var init *Init
	for obs := range s.Observations() {
		if obs.Init != nil {
			init = obs.Init
		}
		if obs.TurnEnd != nil {
			return init
		}
	}
	t.Fatal("the observation channel closed without a turn end")
	return nil
}

func TestSessionReadyOnInitizeControlResponse(t *testing.T) {
	t.Parallel()

	sess := startLateInitSession(t, "")
	ctx := t.Context()

	// Send is accepted although no system/init ever arrived: the initialize
	// control_response alone made the session ready.
	turn, err := sess.Send(ctx, vendor.Input{Text: "hello late init"})
	if err != nil {
		t.Fatalf("Send after the initialize handshake failed: %v", err)
	}
	if turn.ID == "" {
		t.Fatal("expected a non-empty turn id")
	}

	init := drainLateInit(t, sess)
	if init == nil {
		t.Fatal("expected a late system/init observation")
	}
	// The late init still carries identity, model and permission mode
	// (vendor-runtime §5.1), and the slash command list lands with it.
	if init.SessionID != "uuid-fake" {
		t.Fatalf("late init session id = %q, want the fake's id", init.SessionID)
	}
	if init.Model != "claude-sonnet-5-5" || init.PermissionMode != "default" {
		t.Fatalf("late init = %+v, want model and permission mode set", init)
	}
	if cmds := asClaudeSession(t, sess).SlashCommands(); len(cmds) != 2 {
		t.Fatalf("slash commands after the late init = %v, want the vendor list", cmds)
	}
}

func TestSessionLateInitKeepsTheResumeID(t *testing.T) {
	t.Parallel()

	sess := startLateInitSession(t, lateInitResumeID)

	if _, err := sess.Send(t.Context(), vendor.Input{Text: "resume probe"}); err != nil {
		t.Fatalf("Send on the resumed session failed: %v", err)
	}

	// A resumed session whose init arrived late reports the resumed id, so the
	// persisted resume handle stays usable for the next resume (FUG-123).
	init := drainLateInit(t, sess)
	if init == nil {
		t.Fatal("expected a late system/init observation")
	}
	if init.SessionID != lateInitResumeID {
		t.Fatalf("late init session id = %q, want the resumed id", init.SessionID)
	}
}

func TestSessionInitializeErrorFailsTyped(t *testing.T) {
	t.Parallel()

	clk := clock.NewFake(testEpoch())
	exe := fakeClaudeExe(t)
	adapter := NewAdapter(nil, WithClock(clk), WithBinary(exe))
	spec := vendor.StartSpec{
		Cwd:       t.TempDir(),
		Home:      vendor.AccountHome{ConfigDir: fakeInitializeErrorConfigDir},
		SessionID: "session-test-initialize-error",
	}

	// The error answer fails the start immediately: no handshake timer fires.
	_, err := adapter.Start(t.Context(), &spec)
	if err == nil {
		t.Fatal("an initialize error control_response must fail the start")
	}
	if errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("start error code = %v, want failed_precondition", errcode.CodeOf(err))
	}
	if !strings.Contains(err.Error(), "initialize") {
		t.Fatalf("start error = %v, want the initialize rejection", err)
	}
	if clk.Pending() > 0 {
		t.Fatalf("handshake timers left armed after a typed failure: %d", clk.Pending())
	}
}

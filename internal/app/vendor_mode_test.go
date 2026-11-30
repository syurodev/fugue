package app

// FUG-134: the permission mode of a vendor session (vendor-runtime §7,
// host-api §5.1). Only a local principal changes it, through a command with a
// command_id; the host checks the mode against the vendor's allowlist, sends
// the vendor's own switch, and records the mode only after the vendor confirms.

import (
	"context"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func TestSetModeRefusesForbiddenAndUnknownModes(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, "")
	h.start(t, "x1", VendorCodex, "")
	h.start(t, "a1", VendorAGY, "")
	cases := []struct{ session, mode string }{
		{"c1", tModeBypass},
		{"c1", ""},
		{"c1", "manual"},
		{"c1", "plan --dangerously-skip-permissions"},
		{"c1", "Plan"},
		{"x1", "never/danger-full-access"},
		{"x1", "on-request/danger-full-access"},
		{"x1", "never/workspace-write"},
		{"x1", tModePlan},
		{"a1", "dangerously-skip-permissions"},
		{"a1", tModeBypass},
		{"a1", "accept-edits\n"},
	}
	for i, tc := range cases {
		_, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "cmd-" + string(rune('a'+i)), SessionID: tc.session, Mode: tc.mode})
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("%s mode %q: error code = %q, want %q (err: %v)", tc.session, tc.mode, got, errcode.VendorInvalidMode, err)
		}
	}
	for name, ad := range map[string]*modeAdapter{"c1": h.claude, "x1": h.codex, "a1": h.agy} {
		if calls := ad.session(name).setCalls(); len(calls) != 0 {
			t.Fatalf("%s: a refused mode reached the vendor: %v", name, calls)
		}
	}
}

func TestSetModeRefusesNonLocalPrincipals(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, "")
	// The session principal is a model or a tool acting through a vendor
	// session: it never changes the mode (ask-plan AP-04).
	for _, principal := range []string{PrincipalSession, "session-principal", "", "stranger"} {
		_, err := h.svc.SetMode(t.Context(), principal, &SetVendorSessionMode{CommandID: "p-" + principal, SessionID: "c1", Mode: tModePlan})
		requireCode(t, err, errcode.PermissionDenied)
	}
	if calls := h.claude.session("c1").setCalls(); len(calls) != 0 {
		t.Fatalf("a non-local principal reached the vendor: %v", calls)
	}
	if got := h.recordedMode(t, "c1"); got != tModeDefault {
		t.Fatalf("recorded mode = %q, want it unchanged", got)
	}
}

func TestSetModeIsRecordedOnlyAfterTheVendorConfirms(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, "")
	sess := h.claude.session("c1")
	gate := make(chan struct{})
	sess.mu.Lock()
	sess.gate = gate
	sess.mu.Unlock()

	result := make(chan error, 1)
	supervise.Go(t.Context(), "test.set-mode", func(ctx context.Context) error {
		_, err := h.svc.SetMode(ctx, testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: "c1", Mode: tModeAcceptEdits})
		result <- err
		return nil
	})
	testutil.Spin(t, "the switch request to reach the vendor", func() bool { return len(sess.setCalls()) == 1 })
	if got := h.recordedMode(t, "c1"); got != tModeDefault {
		t.Fatalf("mode before the vendor answered = %q, want default", got)
	}
	close(gate)
	if err := <-result; err != nil {
		t.Fatal(err)
	}
	if got := h.recordedMode(t, "c1"); got != tModeAcceptEdits {
		t.Fatalf("mode after the vendor confirmed = %q, want acceptEdits", got)
	}
}

func TestSetModeKeepsTheOldModeWhenTheVendorRefuses(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, tModePlan)
	sess := h.claude.session("c1")
	sess.mu.Lock()
	sess.failWith = errcode.New(errcode.FailedPrecondition, "claude refused the permission mode change: vendor-says-secret-detail")
	sess.mu.Unlock()
	_, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: "c1", Mode: tModeAuto})
	if err == nil {
		t.Fatal("a refused switch must fail")
	}
	if strings.Contains(err.Error(), "vendor-says-secret-detail") {
		t.Fatalf("the vendor's text reached the caller: %v", err)
	}
	if got := h.recordedMode(t, "c1"); got != tModePlan {
		t.Fatalf("mode after a refused switch = %q, want plan", got)
	}
}

func TestSetModeIsIdempotentByCommandID(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, "")
	cmd := &SetVendorSessionMode{CommandID: "same", SessionID: "c1", Mode: tModePlan}
	first, err := h.svc.SetMode(t.Context(), testAppPrincipal, cmd)
	if err != nil {
		t.Fatal(err)
	}
	second, err := h.svc.SetMode(t.Context(), testAppPrincipal, cmd)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(first, second); diff != "" {
		t.Fatalf("a repeated command_id changed the answer (-first +second):\n%s", diff)
	}
	if calls := h.claude.session("c1").setCalls(); len(calls) != 1 {
		t.Fatalf("vendor switch requests = %v, want exactly one", calls)
	}
	_, err = h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "same", SessionID: "c1", Mode: tModeAuto})
	requireCode(t, err, errcode.VendorCommandConflict)
}

func TestSetModeOnAVendorThatCannotSwitchIsAFailedPrecondition(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.claude.plain = true
	h.claude.cap.Mode.Switch = ""
	h.start(t, "c1", VendorClaude, "")
	_, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: "c1", Mode: tModePlan})
	requireCode(t, err, errcode.VendorModeUnsupported)
}

func TestSetModeOnAMissingSessionIsTyped(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	_, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: testNoSession, Mode: tModePlan})
	requireCode(t, err, errcode.VendorSessionNotFound)
}

func TestNextTurnSwitchAnswersPendingAndRecordsOnceTheVendorAppliesIt(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "x1", VendorCodex, "")
	view, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: "x1", Mode: tCodexReadOnly})
	if err != nil {
		t.Fatal(err)
	}
	if view.PermissionMode != tCodexWorkspace || view.PendingPermissionMode != tCodexReadOnly {
		t.Fatalf("view = %+v, want the old mode in effect and the new one pending", view)
	}
	if got := h.recordedMode(t, "x1"); got != tCodexWorkspace {
		t.Fatalf("recorded mode = %q, want it unchanged until the vendor applies it", got)
	}
	// The vendor applies the override on its next turn and reports it.
	sess := h.codex.session("x1")
	sess.mu.Lock()
	sess.mode = sess.pending
	sess.mu.Unlock()
	sess.observations <- vendor.Observation{PermissionMode: tCodexReadOnly}
	testutil.Spin(t, "the applied mode to be recorded", func() bool { return h.recordedMode(t, "x1") == tCodexReadOnly })
}

func TestTheModeTheVendorReportsAtStartIsRecordedNotAssumed(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.agy.reported = tModeAuto
	h.start(t, "a1", VendorAGY, "")
	if got := h.recordedMode(t, "a1"); got != tModeAuto {
		t.Fatalf("recorded mode = %q, want what the vendor reported", got)
	}
	h.start(t, "c1", VendorClaude, tModePlan)
	if got := h.recordedMode(t, "c1"); got != tModePlan {
		t.Fatalf("recorded mode after a start in plan = %q", got)
	}
	if specs := h.claude.startSpecs(); len(specs) != 1 || specs[0].PermissionMode != tModePlan {
		t.Fatalf("start specs = %+v", specs)
	}
}

func TestResumeKeepsTheStoredModeWhenTheVendorSupportsIt(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	const handle = "323e4567-e89b-12d3-a456-426614174000"
	detached := func(id, vendorName, mode string) {
		t.Helper()
		if err := h.f.store.CreateSession(t.Context(), &vendorstore.Session{
			ID: id, Vendor: vendorName, AccountID: vendorDefaultAccount, Role: vendorSessionRole, State: vendorstore.StateDetached,
			ResumeHandle: handle, WorkspaceID: modeHarnessWorkspace, WorkspaceRoot: tRootMain, PermissionMode: mode,
		}); err != nil {
			t.Fatal(err)
		}
	}
	detached("c1", VendorClaude, tModePlan)
	detached("x1", VendorCodex, "never/danger-full-access")
	for _, id := range []string{"c1", "x1"} {
		vendorName := map[string]string{"c1": VendorClaude, "x1": VendorCodex}[id]
		spec := &vendor.StartSpec{SessionID: id}
		if err := h.m.Resume(t.Context(), id, spec); err != nil {
			t.Fatalf("Resume(%s, %s): %v", id, vendorName, err)
		}
	}
	// The allowlisted stored mode is handed to the vendor again.
	if specs := h.claude.startSpecs(); len(specs) != 1 || specs[0].PermissionMode != tModePlan {
		t.Fatalf("claude resume spec = %+v, want the stored plan", specs)
	}
	if got := h.recordedMode(t, "c1"); got != tModePlan {
		t.Fatalf("mode after resume = %q, want plan", got)
	}
	// A stored mode that is not on the allowlist (a policy the user configured
	// outside Fugue) is never sent back: the vendor keeps its own.
	if specs := h.codex.startSpecs(); len(specs) != 1 || specs[0].PermissionMode != "" {
		t.Fatalf("codex resume spec = %+v, want no mode", specs)
	}
	if got := h.recordedMode(t, "x1"); got != tCodexWorkspace {
		t.Fatalf("mode after resume = %q, want what the vendor reports", got)
	}
}

func TestSetModeWritesOneInfoLineWithTheModeNameOnly(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.start(t, "c1", VendorClaude, "")
	if _, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "m1", SessionID: "c1", Mode: tModeAcceptEdits}); err != nil {
		t.Fatal(err)
	}
	var lines []string
	for _, line := range strings.Split(h.logs.String(), "\n") {
		if strings.Contains(line, "permission mode changed") {
			lines = append(lines, line)
		}
	}
	if len(lines) != 1 || !strings.Contains(lines[0], "level=INFO") || !strings.Contains(lines[0], "permission_mode=acceptEdits") ||
		!strings.Contains(lines[0], "vendor=claude") || !strings.Contains(lines[0], "session_id=c1") {
		t.Fatalf("log lines = %q, want one INFO line naming vendor, session and mode", lines)
	}
}

// agy advertises its modes per session; the session carries that list so the
// menu offers only what this session has, while a vendor without a per-session
// list leaves it empty and the capability's allowlist applies.
func TestSessionViewCarriesTheModesAgyAdvertised(t *testing.T) {
	t.Parallel()
	h := newModeHarness(t)
	h.agy.advertised = []string{tModeDefault, tAgyAccept, tModePlan}
	h.start(t, "a1", VendorAGY, "")
	h.start(t, "c1", VendorClaude, "")
	views, _, err := h.svc.List(t.Context(), testAppPrincipal)
	if err != nil {
		t.Fatal(err)
	}
	got := map[string][]string{}
	for i := range views {
		got[views[i].ID] = views[i].AvailablePermissionModes
	}
	if diff := cmp.Diff(map[string][]string{"a1": {tModeDefault, tAgyAccept, tModePlan}, "c1": nil}, got); diff != "" {
		t.Fatalf("available modes by session (-want +got):\n%s", diff)
	}
	view, err := h.svc.SetMode(t.Context(), testAppPrincipal, &SetVendorSessionMode{CommandID: "avail-1", SessionID: "a1", Mode: tModePlan})
	if err != nil || len(view.AvailablePermissionModes) != 3 {
		t.Fatalf("SetMode view = %+v, %v; want the session's list too", view, err)
	}
}

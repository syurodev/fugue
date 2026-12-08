package claude

// FUG-188: the live MCP server controls and the queue/background task
// controls of a running Claude session. Every control rides the
// controlWaiters routing, waits on the vendor's own answer and never echoes
// the vendor's error text, an auth URL or a callback URL (VR-05, §12); a
// refused or unshaped id never reaches stdin.

import (
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
)

func TestMcpStatusParsesTheServerList(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	got, err := sess.McpStatus(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	want := []McpServerStatus{
		{Name: "fugue-bridge", Status: "connected"},
		{Name: "search", Status: "needs-authentication"},
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("mcp status (-want +got):\n%s", diff)
	}
	if requests := sentControlRequests(t, cwd, controlMCPStatus); len(requests) != 1 {
		t.Fatalf("mcp_status requests = %q, want exactly one", requests)
	}
}

func TestMcpControlsSendTheirRequests(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	ctx := t.Context()
	if err := sess.McpReconnect(ctx, "search"); err != nil {
		t.Fatal(err)
	}
	if err := sess.McpToggle(ctx, "search", false); err != nil {
		t.Fatal(err)
	}
	if err := sess.McpSubmitOAuthCallbackURL(ctx, "search", fakeControlCallbackURL); err != nil {
		t.Fatal(err)
	}
	auth, err := sess.McpAuthenticate(ctx, "search")
	if err != nil {
		t.Fatal(err)
	}
	if !auth.CallbackExpected || auth.AuthURL != fakeControlAuthURL {
		t.Fatalf("auth = %+v, want the vendor's URL and the callback expectation", auth)
	}
	recording := readFakeControlStdin(t, cwd)
	for _, want := range []string{
		`"subtype":"mcp_reconnect","name":"search"`,
		`"subtype":"mcp_toggle","name":"search","enabled":false`,
		`"subtype":"mcp_oauth_callback_url","name":"search","callbackUrl":"` + fakeControlCallbackURL + `"`,
		`"subtype":"mcp_authenticate","name":"search"`,
	} {
		if !strings.Contains(recording, want) {
			t.Fatalf("recorded stdin misses %s", want)
		}
	}
}

func TestMcpControlsRefuseInvalidInputBeforeWriting(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	ctx := t.Context()
	for _, name := range []string{"", " ", listingMCPFlag, "srv\nx", strings.Repeat("x", maxMCPNameLength+1)} {
		if err := sess.McpReconnect(ctx, name); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("reconnect %q: %v, want invalid_argument", name, err)
		}
		if err := sess.McpToggle(ctx, name, true); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("toggle %q: %v, want invalid_argument", name, err)
		}
	}
	for _, url := range []string{"", " ", "url\nx"} {
		if err := sess.McpSubmitOAuthCallbackURL(ctx, "search", url); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("callback %q: %v, want invalid_argument", url, err)
		}
	}
	if requests := sentControlRequests(t, cwd, "mcp_"); len(requests) != 0 {
		t.Fatalf("a refused input reached the vendor: %q", requests)
	}
}

func TestMcpControlsRefusalFailsTypedWithoutLeaking(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlRefuseConfigDir)
	ctx := t.Context()
	checks := []struct {
		what string
		err  error
	}{
		{"status", refuseErr(func() error { _, err := sess.McpStatus(ctx); return err })},
		{"reconnect", sess.McpReconnect(ctx, "search")},
		{"toggle", sess.McpToggle(ctx, "search", true)},
		{"authenticate", errOf(sess.McpAuthenticate(ctx, "search"))},
		{"callback", sess.McpSubmitOAuthCallbackURL(ctx, "search", fakeControlCallbackURL)},
	}
	for _, check := range checks {
		if errcode.CodeOf(check.err) != errcode.FailedPrecondition {
			t.Fatalf("%s error = %v, want failed_precondition", check.what, check.err)
		}
		if strings.Contains(check.err.Error(), fakeControlVendorText) {
			t.Fatalf("%s error leaks the vendor text: %v", check.what, check.err)
		}
	}
}

// refuseErr and errOf adapt the two return shapes to one error value.
func refuseErr(fn func() error) error { return fn() }

func errOf(_ any, err error) error { return err }

// TestControlSecretsNeverReachTheLog pins the §12 rule: the OAuth URL the
// vendor reports and the callback URL the host submits never appear in the
// session log, which carries frame counts only.
func TestControlSecretsNeverReachTheLog(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	var buf testutil.SyncBuffer
	logger := slog.New(slog.NewTextHandler(&buf, &slog.HandlerOptions{Level: slog.LevelDebug}))
	cwd := t.TempDir()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: cwd, Home: vendor.AccountHome{ConfigDir: fakeControlOKConfigDir},
		SessionID: "session-test-control-log", Logger: logger,
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	defer closeSession(t, ctx, sess)
	claude := asClaudeSession(t, sess)
	if _, err := claude.McpAuthenticate(ctx, "search"); err != nil {
		t.Fatal(err)
	}
	if err := claude.McpSubmitOAuthCallbackURL(ctx, "search", fakeControlCallbackURL); err != nil {
		t.Fatal(err)
	}
	logged := buf.String()
	if strings.Contains(logged, "secret-auth-code-xyz") || strings.Contains(logged, "secret-callback-code-xyz") {
		t.Fatalf("a control secret reached the log: %s", logged)
	}
	if !strings.Contains(logged, "type=control_request") {
		t.Fatalf("the protocol frame log is missing: %s", logged)
	}
}

func TestTaskControlsSendTheirRequests(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	ctx := t.Context()
	cancelled, err := sess.CancelAsyncMessage(ctx, "uuid-queued-1")
	if err != nil || !cancelled {
		t.Fatalf("CancelAsyncMessage = (%v, %v), want (true, nil)", cancelled, err)
	}
	background, err := sess.BackgroundTask(ctx, "toolu-9")
	if err != nil || !background {
		t.Fatalf("BackgroundTask = (%v, %v), want (true, nil)", background, err)
	}
	if err := sess.StopTask(ctx, "task-1"); err != nil {
		t.Fatal(err)
	}
	recording := readFakeControlStdin(t, cwd)
	for _, want := range []string{
		`"subtype":"cancel_async_message","uuid":"uuid-queued-1"`,
		`"subtype":"background_tasks","tool_use_id":"toolu-9"`,
		`"subtype":"stop_task","task_id":"task-1"`,
	} {
		if !strings.Contains(recording, want) {
			t.Fatalf("recorded stdin misses %s", want)
		}
	}
}

func TestTaskControlsRefuseInvalidInputBeforeWriting(t *testing.T) {
	t.Parallel()
	sess, cwd := startControlSession(t, fakeControlOKConfigDir)
	ctx := t.Context()
	for _, id := range []string{"", " ", "--add-dir", "id\nx", strings.Repeat("x", maxControlIDLength+1)} {
		if _, err := sess.CancelAsyncMessage(ctx, id); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("cancel %q: %v, want invalid_argument", id, err)
		}
		if err := sess.StopTask(ctx, id); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("stop %q: %v, want invalid_argument", id, err)
		}
		if _, err := sess.BackgroundTask(ctx, id); errcode.CodeOf(err) != errcode.InvalidArgument {
			t.Fatalf("background %q: %v, want invalid_argument", id, err)
		}
	}
	if requests := sentControlRequests(t, cwd, controlCancelAsyncMessage); len(requests) != 0 {
		t.Fatalf("a refused id reached the vendor: %q", requests)
	}
}

func TestTaskControlsRefusalFailsTypedWithoutLeaking(t *testing.T) {
	t.Parallel()
	sess, _ := startControlSession(t, fakeControlRefuseConfigDir)
	ctx := t.Context()
	if _, err := sess.CancelAsyncMessage(ctx, "uuid-1"); errcode.CodeOf(err) != errcode.FailedPrecondition || strings.Contains(err.Error(), fakeControlVendorText) {
		t.Fatalf("cancel error = %v, want failed_precondition without the vendor text", err)
	}
	if err := sess.StopTask(ctx, "task-1"); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("stop error = %v, want failed_precondition", err)
	}
	if _, err := sess.BackgroundTask(ctx, "toolu-1"); errcode.CodeOf(err) != errcode.FailedPrecondition {
		t.Fatalf("background error = %v, want failed_precondition", err)
	}
}

// TestInterruptCancelQueuedReturnsTheReceipt pins the queued interrupt: the
// running turn is interrupted, the vendor's receipt comes back and the turn
// ends through the stream.
func TestInterruptCancelQueuedReturnsTheReceipt(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeControlTurnConfigDir},
		SessionID: "session-test-cancel-queued",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	defer closeSession(t, ctx, sess)
	turn, err := sess.Send(ctx, vendor.Input{Text: "keep the turn running"})
	if err != nil {
		t.Fatalf("Send: %v", err)
	}
	waitForRunningTurn(t, asClaudeSession(t, sess))
	receipt, err := asClaudeSession(t, sess).InterruptCancelQueued(ctx, turn)
	if err != nil {
		t.Fatalf("InterruptCancelQueued: %v", err)
	}
	if diff := cmp.Diff(InterruptReceipt{Cancelled: []string{"uuid-queued-1"}}, receipt); diff != "" {
		t.Fatalf("receipt (-want +got):\n%s", diff)
	}
}

func TestInterruptCancelQueuedRefusesWithoutARunningTurn(t *testing.T) {
	t.Parallel()
	ctx := t.Context()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(ctx, &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeControlTurnConfigDir},
		SessionID: "session-test-cancel-queued-idle",
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	defer closeSession(t, ctx, sess)
	_, err = asClaudeSession(t, sess).InterruptCancelQueued(ctx, vendor.TurnRef{ID: "no-turn"})
	if !errors.Is(err, vendor.ErrTurnNotRunning) {
		t.Fatalf("error = %v, want ErrTurnNotRunning", err)
	}
}

// readFakeControlStdin reads the whole recording file the control fake writes.
func readFakeControlStdin(t *testing.T, cwd string) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(filepath.Join(cwd, fakeControlStdinFile)))
	if err != nil {
		t.Fatal(err)
	}
	return string(raw)
}

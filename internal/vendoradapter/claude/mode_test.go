package claude

// FUG-134: the permission mode of a Claude session (vendor-runtime §7). The
// mode is set and switched only through the vendor's own set_permission_mode
// control request, never through argv, and a mode counts only once the vendor
// answered. The wire shape was measured on claude 2.1.332 with no prompt sent.

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	modePlan        = "plan"
	modeAcceptEdits = "acceptEdits"
	modeBypass      = "bypassPermissions"
)

func startModeSession(t *testing.T, configDir, mode string) (vendor.Session, string) {
	t.Helper()
	cwd := t.TempDir()
	adapter := NewAdapter(nil, WithBinary(fakeClaudeExe(t)))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		Cwd: cwd, Home: vendor.AccountHome{ConfigDir: configDir}, SessionID: "session-test-mode", PermissionMode: mode,
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeSession(t, t.Context(), sess) })
	return sess, cwd
}

func sentModeRequests(t *testing.T, cwd string) []string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Clean(filepath.Join(cwd, fakeModeStdinFile)))
	if err != nil {
		t.Fatal(err)
	}
	var out []string
	for _, line := range strings.Split(strings.TrimSpace(string(raw)), "\n") {
		if strings.Contains(line, `"set_permission_mode"`) {
			out = append(out, line)
		}
	}
	return out
}

func switcherOf(t *testing.T, s vendor.Session) vendor.ModeSwitcher {
	t.Helper()
	sw, ok := s.(vendor.ModeSwitcher)
	if !ok {
		t.Fatalf("%T cannot switch its permission mode", s)
	}
	return sw
}

func asModeReporter(t *testing.T, s vendor.Session) vendor.ModeReporter {
	t.Helper()
	r, ok := s.(vendor.ModeReporter)
	if !ok {
		t.Fatalf("%T does not report its permission mode", s)
	}
	return r
}

func TestCapabilityListsTheAllowedModesAndNeverBypass(t *testing.T) {
	t.Parallel()
	got := Capability().Mode
	want := vendor.ModeCapability{
		Modes: []string{modeDefault, modeAcceptEdits, modePlan, "auto", "dontAsk"},
		Info: []vendor.ModeInfo{
			{ID: modeDefault, Label: "Default"},
			{ID: modeAcceptEdits, Label: "Accept edits"},
			{ID: modePlan, Label: "Plan"},
			{ID: "auto", Label: "Auto", AutoApproves: true},
			{ID: "dontAsk", Label: "Don't ask"},
		},
		Switch: vendor.ModeSwitchImmediate,
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("mode capability (-want +got):\n%s", diff)
	}
	if slices.Contains(got.Modes, modeBypass) {
		t.Fatal("bypassPermissions must never be listed")
	}
}

func TestPermissionModeStaysOutOfArgv(t *testing.T) {
	t.Parallel()
	argv, err := BuildArgv("claude", &vendor.StartSpec{PermissionMode: modePlan})
	if err != nil {
		t.Fatal(err)
	}
	for _, arg := range argv {
		if strings.Contains(arg, "permission-mode") || arg == modePlan {
			t.Fatalf("argv carries the mode: %v", argv)
		}
	}
}

func TestStartRefusesForbiddenOrUnknownModesBeforeSpawn(t *testing.T) {
	t.Parallel()
	for _, mode := range []string{modeBypass, "manual", "--dangerously-skip-permissions", "plan --x", "PLAN", "../plan"} {
		_, err := BuildArgv("claude", &vendor.StartSpec{PermissionMode: mode})
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, got, errcode.VendorInvalidMode)
		}
	}
}

func TestStartSetsTheModeThroughTheControlRequest(t *testing.T) {
	t.Parallel()
	sess, cwd := startModeSession(t, fakeModeConfigDir, modePlan)
	if got := asModeReporter(t, sess).PermissionMode(); got != modePlan {
		t.Fatalf("mode after start = %q, want plan", got)
	}
	requests := sentModeRequests(t, cwd)
	if len(requests) != 1 || !strings.Contains(requests[0], `"request":{"subtype":"set_permission_mode","mode":"`+modePlan+`"}`) {
		t.Fatalf("set_permission_mode requests = %q, want exactly one for plan", requests)
	}
}

func TestStartReadsTheVendorsOwnModeWithoutSettingOne(t *testing.T) {
	t.Parallel()
	sess, cwd := startModeSession(t, fakeModeConfigDir, "")
	// The CLI reports its alias manual for the default mode; the adapter keeps
	// the protocol name.
	if got := asModeReporter(t, sess).PermissionMode(); got != modeDefault {
		t.Fatalf("mode after start = %q, want the vendor's reported default", got)
	}
	if requests := sentModeRequests(t, cwd); len(requests) != 0 {
		t.Fatalf("a start without a mode sent %q", requests)
	}
}

func TestSetPermissionModeSendsTheRequestAndRecordsTheAnswer(t *testing.T) {
	t.Parallel()
	sess, cwd := startModeSession(t, fakeModeConfigDir, "")
	res, err := switcherOf(t, sess).SetPermissionMode(t.Context(), modeAcceptEdits)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(vendor.ModeResult{Mode: modeAcceptEdits, Applied: true}, res); diff != "" {
		t.Fatalf("result (-want +got):\n%s", diff)
	}
	if got := asModeReporter(t, sess).PermissionMode(); got != modeAcceptEdits {
		t.Fatalf("reported mode = %q", got)
	}
	requests := sentModeRequests(t, cwd)
	if len(requests) != 1 || !strings.Contains(requests[0], `"mode":"`+modeAcceptEdits+`"`) || !strings.Contains(requests[0], `"type":"control_request"`) {
		t.Fatalf("requests = %q", requests)
	}
}

func TestSetPermissionModeKeepsTheOldModeWhenTheVendorRefuses(t *testing.T) {
	t.Parallel()
	sess, _ := startModeSession(t, fakeModeRefuseConfigDir, "")
	_, err := switcherOf(t, sess).SetPermissionMode(t.Context(), "auto")
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if strings.Contains(err.Error(), fakeModeVendorText) {
		t.Fatalf("the vendor's error text leaked: %v", err)
	}
	if got := asModeReporter(t, sess).PermissionMode(); got != modeDefault {
		t.Fatalf("mode after a refused switch = %q, want default", got)
	}
}

func TestSetPermissionModeRecordsTheModeTheVendorReports(t *testing.T) {
	t.Parallel()
	sess, _ := startModeSession(t, fakeModeClampConfigDir, "")
	res, err := switcherOf(t, sess).SetPermissionMode(t.Context(), "dontAsk")
	if err != nil {
		t.Fatal(err)
	}
	if res.Mode != modeDefault || asModeReporter(t, sess).PermissionMode() != modeDefault {
		t.Fatalf("result = %+v, want the mode the vendor reported (default)", res)
	}
}

func TestSetPermissionModeRefusesForbiddenModesWithoutSending(t *testing.T) {
	t.Parallel()
	sess, cwd := startModeSession(t, fakeModeConfigDir, "")
	for _, mode := range []string{modeBypass, "", "manual", "plan\",\"x\":\"y", "acceptEdits "} {
		_, err := switcherOf(t, sess).SetPermissionMode(t.Context(), mode)
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, got, errcode.VendorInvalidMode)
		}
	}
	if requests := sentModeRequests(t, cwd); len(requests) != 0 {
		t.Fatalf("a refused mode reached the vendor: %q", requests)
	}
}

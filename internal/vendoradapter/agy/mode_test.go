package agy

// FUG-134: the permission mode of an agy session (vendor-runtime §7). ACP
// session/new and session/load report the current mode and the modes the
// account offers; session/set_mode changes it and answers with an empty result
// (measured on agy 1.5.20 with no prompt sent). The mode counts only on that
// answer, and a mode agy does not advertise is never sent.

import (
	"encoding/json"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/vendor"
)

const (
	modeDefault     = "default"
	modePlan        = "plan"
	modeAcceptEdits = "accept-edits"
)

func startModeSession(t *testing.T, mode, resumeID string, refuse bool) (*Session, string, error) {
	t.Helper()
	rpcLog := filepath.Join(t.TempDir(), "rpcs.jsonl")
	dir := fakeRecordRPCsConfigDir
	if refuse {
		dir = fakeModeRefuseConfigDir
	}
	adapter := newTestAdapter(t, clock.NewFake(testEpoch()))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		SessionID: "fugue-sess-mode", Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: dir + ":" + rpcLog},
		HostEnv: adapter.HostEnv, PermissionMode: mode, ResumeSessionID: resumeID,
	})
	if err != nil {
		return nil, rpcLog, err
	}
	typed, ok := sess.(*Session)
	if !ok {
		t.Fatalf("expected *Session, got %T", sess)
	}
	t.Cleanup(func() {
		if _, closeErr := typed.Close(t.Context(), vendor.CloseUserRequest); closeErr != nil {
			t.Errorf("Close: %v", closeErr)
		}
	})
	return typed, rpcLog, nil
}

func setModeRequests(t *testing.T, rpcLog string) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, line := range nonEmptyLines(string(readFile(t, rpcLog))) {
		var req struct {
			Method string         `json:"method"`
			Params map[string]any `json:"params"`
		}
		if json.Unmarshal([]byte(line), &req) == nil && req.Method == MethodSessionSetMode {
			out = append(out, req.Params)
		}
	}
	return out
}

func TestCapabilityListsTheAllowedModesAndNeverSkipPermissions(t *testing.T) {
	t.Parallel()
	got := Capability().Mode
	want := vendor.ModeCapability{
		Modes: []string{modeDefault, modeAcceptEdits, modePlan, "auto"},
		Info: []vendor.ModeInfo{
			{ID: modeDefault, Label: "Default"},
			{ID: modeAcceptEdits, Label: "Accept edits"},
			{ID: modePlan, Label: "Plan"},
			{ID: "auto", Label: "Auto", AutoApproves: true},
		},
		Switch: vendor.ModeSwitchImmediate,
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("mode capability (-want +got):\n%s", diff)
	}
	for _, mode := range got.Modes {
		if strings.Contains(mode, "skip") || strings.Contains(mode, "bypass") {
			t.Fatalf("mode %q must never be listed", mode)
		}
	}
}

// agy advertises the modes a session offers; the host lists only those, so the
// menu never offers what the account does not have.
func TestAvailableModesAreWhatAgyAdvertisedIntersectedWithTheAllowlist(t *testing.T) {
	t.Parallel()
	sess, _, err := startModeSession(t, "", "", false)
	if err != nil {
		t.Fatal(err)
	}
	// The fake, like agy 1.5.20 here, advertises no auto.
	if diff := cmp.Diff([]string{modeDefault, modeAcceptEdits, modePlan}, sess.AvailablePermissionModes()); diff != "" {
		t.Fatalf("available modes (-want +got):\n%s", diff)
	}
}

func TestStartRefusesUnknownModesBeforeSpawnAndKeepsModeOutOfArgv(t *testing.T) {
	t.Parallel()
	for _, mode := range []string{"dangerously-skip-permissions", "--dangerously-skip-permissions", "bypass", "Plan", "plan --x", "accept_edits"} {
		_, err := BuildArgv(testAgyBin, &vendor.StartSpec{PermissionMode: mode})
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, got, errcode.VendorInvalidMode)
		}
	}
	argv, err := BuildArgv(testAgyBin, &vendor.StartSpec{PermissionMode: modePlan})
	if err != nil {
		t.Fatal(err)
	}
	if slices.Contains(argv, "--mode") || slices.Contains(argv, modePlan) {
		t.Fatalf("a mode must stay out of argv: %v", argv)
	}
}

func TestStartReadsTheVendorsCurrentModeAndSetsNone(t *testing.T) {
	t.Parallel()
	sess, rpcLog, err := startModeSession(t, "", "", false)
	if err != nil {
		t.Fatal(err)
	}
	if got := sess.PermissionMode(); got != modeDefault {
		t.Fatalf("reported mode = %q, want what session/new reported", got)
	}
	if reqs := setModeRequests(t, rpcLog); len(reqs) != 0 {
		t.Fatalf("a start without a mode sent %v", reqs)
	}
}

func TestStartSetsTheModeWithSetMode(t *testing.T) {
	t.Parallel()
	sess, rpcLog, err := startModeSession(t, modePlan, "", false)
	if err != nil {
		t.Fatal(err)
	}
	if got := sess.PermissionMode(); got != modePlan {
		t.Fatalf("mode after start = %q, want plan", got)
	}
	reqs := setModeRequests(t, rpcLog)
	if len(reqs) != 1 || reqs[0]["modeId"] != modePlan || reqs[0]["sessionId"] != "session-uuid-0001" {
		t.Fatalf("session/set_mode requests = %v, want one for plan on the ACP session", reqs)
	}
}

func TestResumeRestoresTheStoredMode(t *testing.T) {
	t.Parallel()
	sess, rpcLog, err := startModeSession(t, modeAcceptEdits, "11111111-1111-4111-8111-111111111111", false)
	if err != nil {
		t.Fatal(err)
	}
	if got := sess.PermissionMode(); got != modeAcceptEdits {
		t.Fatalf("mode after load = %q", got)
	}
	if reqs := setModeRequests(t, rpcLog); len(reqs) != 1 || reqs[0]["modeId"] != modeAcceptEdits {
		t.Fatalf("set_mode requests after session/load = %v", reqs)
	}
}

func TestStartFailsTypedWhenTheVendorDoesNotOfferTheMode(t *testing.T) {
	t.Parallel()
	// The fake, like agy 1.5.20 here, does not advertise auto.
	_, rpcLog, err := startModeSession(t, "auto", "", false)
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if reqs := setModeRequests(t, rpcLog); len(reqs) != 0 {
		t.Fatalf("an unadvertised mode was sent: %v", reqs)
	}
}

func TestSetPermissionModeSendsSetModeAndRecordsTheAnswer(t *testing.T) {
	t.Parallel()
	sess, rpcLog, err := startModeSession(t, "", "", false)
	if err != nil {
		t.Fatal(err)
	}
	res, err := sess.SetPermissionMode(t.Context(), modeAcceptEdits)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(vendor.ModeResult{Mode: modeAcceptEdits, Applied: true}, res); diff != "" {
		t.Fatalf("result (-want +got):\n%s", diff)
	}
	if got := sess.PermissionMode(); got != modeAcceptEdits {
		t.Fatalf("reported mode = %q", got)
	}
	if reqs := setModeRequests(t, rpcLog); len(reqs) != 1 || reqs[0]["modeId"] != modeAcceptEdits {
		t.Fatalf("requests = %v", reqs)
	}
}

func TestSetPermissionModeKeepsTheOldModeWhenTheVendorRefuses(t *testing.T) {
	t.Parallel()
	sess, _, err := startModeSession(t, "", "", true)
	if err != nil {
		t.Fatal(err)
	}
	_, err = sess.SetPermissionMode(t.Context(), modePlan)
	if got := errcode.CodeOf(err); got != errcode.FailedPrecondition {
		t.Fatalf("error code = %q, want failed_precondition (err: %v)", got, err)
	}
	if strings.Contains(err.Error(), "vendor-says-secret-detail") {
		t.Fatalf("the vendor's error text leaked: %v", err)
	}
	if got := sess.PermissionMode(); got != modeDefault {
		t.Fatalf("mode after a refused switch = %q, want default", got)
	}
}

func TestSetPermissionModeRefusesForbiddenAndUnofferedModesWithoutSending(t *testing.T) {
	t.Parallel()
	sess, rpcLog, err := startModeSession(t, "", "", false)
	if err != nil {
		t.Fatal(err)
	}
	for _, mode := range []string{"dangerously-skip-permissions", "", "bypass", "plan\",\"x\":\"y"} {
		if _, setErr := sess.SetPermissionMode(t.Context(), mode); errcode.CodeOf(setErr) != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, errcode.CodeOf(setErr), errcode.VendorInvalidMode)
		}
	}
	if _, setErr := sess.SetPermissionMode(t.Context(), "auto"); errcode.CodeOf(setErr) != errcode.FailedPrecondition {
		t.Fatalf("an allowlisted mode agy does not advertise: error code = %q, want failed_precondition", errcode.CodeOf(setErr))
	}
	if reqs := setModeRequests(t, rpcLog); len(reqs) != 0 {
		t.Fatalf("refused modes reached the vendor: %v", reqs)
	}
}

package codex

// FUG-134: the permission mode of a Codex session (vendor-runtime §7). A mode
// is an approval policy plus a sandbox level, set on thread/start and
// thread/resume, and switched on a running thread only as an override carried
// by the next turn/start ("for this turn and subsequent turns" in the 0.167
// schema). The mode counts once the vendor accepted that turn.

import (
	"bufio"
	"encoding/json"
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
	approvalOnRequest  = "on-request"
	promptHello        = "hello"
	modeReadOnly       = approvalOnRequest + "/read-only"
	modeWorkspaceWrite = "on-request/workspace-write"
)

func startModeSession(t *testing.T, mode, resumeID string) (vendor.Session, string) {
	t.Helper()
	rpcLog := filepath.Join(t.TempDir(), "rpcs.jsonl")
	adapter := NewAdapter(nil, WithBinary(fakeCodexBinary(t)))
	sess, err := adapter.Start(t.Context(), &vendor.StartSpec{
		Cwd: t.TempDir(), Home: vendor.AccountHome{ConfigDir: fakeRecordRPCsConfigDir + ":" + rpcLog},
		SessionID: "session-mode", PermissionMode: mode, ResumeSessionID: resumeID,
	})
	if err != nil {
		t.Fatalf("Start: %v", err)
	}
	t.Cleanup(func() { closeTestSession(t, sess) })
	return sess, rpcLog
}

type loggedRPC struct {
	Method string          `json:"method"`
	Params json.RawMessage `json:"params"`
}

func loggedRPCs(t *testing.T, path, method string) []loggedRPC {
	t.Helper()
	f, err := os.Open(filepath.Clean(path))
	if err != nil {
		t.Fatal(err)
	}
	var out []loggedRPC
	scanner := bufio.NewScanner(f)
	scanner.Buffer(make([]byte, 64<<10), 2<<20)
	for scanner.Scan() {
		var rpc loggedRPC
		if json.Unmarshal(scanner.Bytes(), &rpc) == nil && rpc.Method == method {
			out = append(out, rpc)
		}
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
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

func codexSession(t *testing.T, s vendor.Session) *Session {
	t.Helper()
	typed, ok := s.(*Session)
	if !ok {
		t.Fatalf("expected *Session, got %T", s)
	}
	return typed
}

func reportedMode(t *testing.T, s vendor.Session) string {
	t.Helper()
	r, ok := s.(vendor.ModeReporter)
	if !ok {
		t.Fatalf("%T does not report its permission mode", s)
	}
	return r.PermissionMode()
}

// The list mirrors Codex's own built-in approval presets: Read Only and Default
// (read and edit in the workspace, ask for the rest). Its third preset, Full
// Access, is danger-full-access with no approval and stays forbidden (§8).
func TestCapabilityListsTheBuiltInPresetsAndNeverFullAccess(t *testing.T) {
	t.Parallel()
	got := Capability().Mode
	want := vendor.ModeCapability{
		Modes:  []string{modeReadOnly, modeWorkspaceWrite},
		Info:   []vendor.ModeInfo{{ID: modeReadOnly, Label: "Read Only"}, {ID: modeWorkspaceWrite, Label: "Default"}},
		Switch: vendor.ModeSwitchNextTurn,
	}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Fatalf("mode capability (-want +got):\n%s", diff)
	}
	for _, mode := range got.Modes {
		if strings.Contains(mode, "danger-full-access") || strings.HasPrefix(mode, "never") {
			t.Fatalf("mode %q must never be listed", mode)
		}
	}
}

func TestStartRefusesForbiddenOrUnknownModesBeforeSpawn(t *testing.T) {
	t.Parallel()
	for _, mode := range []string{"never/danger-full-access", "on-request/danger-full-access", "never/workspace-write", "on-request", "danger-full-access", "on-request/read-only --yolo", "UNTRUSTED/workspace-write", "untrusted/workspace-write"} {
		_, err := BuildArgv(defaultTestCodexBin, &vendor.StartSpec{PermissionMode: mode})
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, got, errcode.VendorInvalidMode)
		}
	}
	argv, err := BuildArgv(defaultTestCodexBin, &vendor.StartSpec{PermissionMode: modeReadOnly})
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff([]string{defaultTestCodexBin, codexAppServerArg}, argv); diff != "" {
		t.Fatalf("a mode must stay out of argv (-want +got):\n%s", diff)
	}
}

func TestStartSetsThePolicyOnThreadStartAndReadsItBack(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, modeReadOnly, "")
	starts := loggedRPCs(t, rpcLog, MethodThreadStart)
	if len(starts) != 1 {
		t.Fatalf("thread/start calls = %d, want 1", len(starts))
	}
	var params map[string]any
	if err := json.Unmarshal(starts[0].Params, &params); err != nil {
		t.Fatal(err)
	}
	if params["approvalPolicy"] != approvalOnRequest || params["sandbox"] != "read-only" {
		t.Fatalf("thread/start params = %v, want approvalPolicy on-request and sandbox read-only", params)
	}
	if got := reportedMode(t, sess); got != modeReadOnly {
		t.Fatalf("mode after start = %q, want %q", got, modeReadOnly)
	}
}

func TestStartWithoutAModeKeepsCodexsOwnPolicyAndReportsIt(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, "", "")
	var params map[string]any
	if err := json.Unmarshal(loggedRPCs(t, rpcLog, MethodThreadStart)[0].Params, &params); err != nil {
		t.Fatal(err)
	}
	if _, ok := params["approvalPolicy"]; ok {
		t.Fatalf("thread/start params = %v: no policy may be sent without a mode (VR-04)", params)
	}
	if _, ok := params["sandbox"]; ok {
		t.Fatalf("thread/start params = %v: no sandbox may be sent without a mode (VR-04)", params)
	}
	if got := reportedMode(t, sess); got != modeWorkspaceWrite {
		t.Fatalf("reported mode = %q, want the vendor's own %q", got, modeWorkspaceWrite)
	}
}

func TestResumeRestoresTheStoredMode(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, modeReadOnly, "019a8000-0000-7000-8000-000000000001")
	resumes := loggedRPCs(t, rpcLog, MethodThreadResume)
	if len(resumes) != 1 || !strings.Contains(string(resumes[0].Params), `"approvalPolicy":"on-request"`) || !strings.Contains(string(resumes[0].Params), `"sandbox":"read-only"`) {
		t.Fatalf("thread/resume calls = %+v, want one carrying on-request and read-only", resumes)
	}
	if got := reportedMode(t, sess); got != modeReadOnly {
		t.Fatalf("mode after resume = %q", got)
	}
}

func TestSwitchIsHeldForTheNextTurnAndRecordedOnlyWhenTheVendorAcceptsIt(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, "", "")
	before := len(loggedRPCs(t, rpcLog, MethodTurnStart))
	res, err := switcherOf(t, sess).SetPermissionMode(t.Context(), modeReadOnly)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(vendor.ModeResult{Mode: modeWorkspaceWrite, Applied: false}, res); diff != "" {
		t.Fatalf("result (-want +got):\n%s", diff)
	}
	if got := reportedMode(t, sess); got != modeWorkspaceWrite {
		t.Fatalf("mode before the next turn = %q, want it unchanged", got)
	}
	if n := len(loggedRPCs(t, rpcLog, MethodTurnStart)); n != before {
		t.Fatalf("a staged switch sent %d turn/start requests", n-before)
	}

	if _, err = sess.Send(t.Context(), vendor.Input{Text: promptHello}); err != nil {
		t.Fatal(err)
	}
	saw := drainMode(codexSession(t, sess).Observations())
	assertOverrideOnFirstTurn(t, loggedRPCs(t, rpcLog, MethodTurnStart))
	if saw != modeReadOnly || reportedMode(t, sess) != modeReadOnly {
		t.Fatalf("mode after the accepted turn = %q (observed %q), want %q", reportedMode(t, sess), saw, modeReadOnly)
	}

	// A later turn carries no override: the thread keeps the policy.
	if _, err = sess.Send(t.Context(), vendor.Input{Text: "again"}); err != nil {
		t.Fatal(err)
	}
	drainToTurnEnd(t, codexSession(t, sess).Observations())
	second := loggedRPCs(t, rpcLog, MethodTurnStart)[1]
	if strings.Contains(string(second.Params), "approvalPolicy") || strings.Contains(string(second.Params), "sandboxPolicy") {
		t.Fatalf("the second turn repeated the override: %s", second.Params)
	}
}

// drainMode reads observations until it has seen both the turn end and a
// reported permission mode: the vendor's turn can end before the adapter
// reports the mode it accepted with that turn.
func drainMode(obsCh <-chan Observation) string {
	var saw string
	ended := false
	for obs := range obsCh {
		if obs.PermissionMode != "" {
			saw = obs.PermissionMode
		}
		ended = ended || obs.TurnEnd != nil
		if ended && saw != "" {
			break
		}
	}
	return saw
}

func assertOverrideOnFirstTurn(t *testing.T, turns []loggedRPC) {
	t.Helper()
	if len(turns) != 1 {
		t.Fatalf("turn/start calls = %d, want 1", len(turns))
	}
	var params map[string]any
	if err := json.Unmarshal(turns[0].Params, &params); err != nil {
		t.Fatal(err)
	}
	policy, ok := params["sandboxPolicy"].(map[string]any)
	if !ok {
		t.Fatalf("turn/start params = %v carry no sandboxPolicy", params)
	}
	if params["approvalPolicy"] != approvalOnRequest || policy["type"] != "readOnly" {
		t.Fatalf("turn/start params = %v, want the override on-request and readOnly", params)
	}
}

func TestSwitchToTheCurrentModeStagesNothing(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, modeReadOnly, "")
	res, err := switcherOf(t, sess).SetPermissionMode(t.Context(), modeReadOnly)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(vendor.ModeResult{Mode: modeReadOnly, Applied: true}, res); diff != "" {
		t.Fatalf("result (-want +got):\n%s", diff)
	}
	if _, err := sess.Send(t.Context(), vendor.Input{Text: promptHello}); err != nil {
		t.Fatal(err)
	}
	drainToTurnEnd(t, codexSession(t, sess).Observations())
	if params := string(loggedRPCs(t, rpcLog, MethodTurnStart)[0].Params); strings.Contains(params, "approvalPolicy") {
		t.Fatalf("nothing should have been staged: %s", params)
	}
}

func TestSwitchRefusesForbiddenModesAndStagesNothing(t *testing.T) {
	t.Parallel()
	sess, rpcLog := startModeSession(t, "", "")
	for _, mode := range []string{"never/danger-full-access", "on-request/danger-full-access", "", "never/workspace-write"} {
		_, err := switcherOf(t, sess).SetPermissionMode(t.Context(), mode)
		if got := errcode.CodeOf(err); got != errcode.VendorInvalidMode {
			t.Fatalf("mode %q: error code = %q, want %q", mode, got, errcode.VendorInvalidMode)
		}
	}
	if _, err := sess.Send(t.Context(), vendor.Input{Text: promptHello}); err != nil {
		t.Fatal(err)
	}
	drainToTurnEnd(t, codexSession(t, sess).Observations())
	params := string(loggedRPCs(t, rpcLog, MethodTurnStart)[0].Params)
	if slices.ContainsFunc([]string{"approvalPolicy", "sandboxPolicy", "danger"}, func(s string) bool { return strings.Contains(params, s) }) {
		t.Fatalf("a refused mode reached the vendor: %s", params)
	}
}

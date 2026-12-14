package app

// The Claude control-channel approval relay (FUG-188): can_use_tool arrives
// as a vendor server request and is relayed verbatim through the interaction
// owner; only the user's own choice resolves it, and a retried request is
// answered from the relay tombstone without a second ask (VR-05). The bridge
// serves no approve tool and the argv carries no permission prompt tool: the
// control channel is the approval surface (owner decision 2026-12-06).

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/config"
	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type approveFixture struct {
	hp      *HostProcess
	rt      *HostRuntime
	svc     *VendorService
	tools   *SessionToolService
	inter   *InteractionService
	clk     *clock.Fake
	session VendorSessionView
	binding SessionBinding
	rootDir string
}

func newApproveFixture(t *testing.T) *approveFixture {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	clk := clock.NewFake(time.Unix(100, 0))
	hp, err := StartHost(t.Context(), &HostDeps{
		DataDir: cheapVaultDataDir(t), WorkspaceEnv: config.MapEnv{config.EnvFugueHome: filepath.Join(t.TempDir(), "Fugue")},
		Config: testHostConfig(), Clock: clk, IDs: ids.NewUUIDv7(clk, ids.NewDeterministic("approve-test")),
		Transport: newScriptedTransport(), VendorBinary: exe, GitBinary: testGitBinary(t), OCRBinary: testNoOCRBinary(),
		Bridge: VendorBridge{Binary: exe, Socket: filepath.Join(t.TempDir(), "host.sock")},
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := hp.Close(); closeErr != nil {
			t.Errorf("close host: %v", closeErr)
		}
	})
	unlockCheapVault(t, hp)
	return startApproveSession(t, hp, clk)
}

func startApproveSession(t *testing.T, hp *HostProcess, clk *clock.Fake) *approveFixture {
	t.Helper()
	rt := hp.Runtime()
	svc, err := rt.VendorService()
	if err != nil {
		t.Fatal(err)
	}
	tools, err := rt.SessionTools()
	if err != nil {
		t.Fatal(err)
	}
	ws, err := rt.CreateWorkspace(t.Context(), testAppPrincipal, "approve-ws")
	if err != nil {
		t.Fatal(err)
	}
	rootDir := t.TempDir()
	raw := []byte("name = \"approve-ws\"\n[[roots]]\nname = \"main\"\npath = \"" + filepath.ToSlash(rootDir) + "\"\naccess = \"rw\"\n")
	if _, cfgErr := rt.UpdateWorkspaceConfig(t.Context(), testAppPrincipal, ws.ID, raw, ws.ConfigHash); cfgErr != nil {
		t.Fatal(cfgErr)
	}
	sub, err := rt.Subscribe(t.Context(), SubscribeParams{Principal: testAppPrincipal, Topic: TopicVendorSessions})
	if err != nil {
		t.Fatal(err)
	}
	defer sub.Close()
	session, err := svc.Start(t.Context(), testAppPrincipal, &StartVendorSession{CommandID: "approve-start", Vendor: VendorClaude, WorkspaceID: ws.ID})
	if err != nil {
		t.Fatal(err)
	}
	awaitSessionState(t, sub, session.ID, "ready")
	tools.tokens.mu.Lock()
	binding, ok := tools.tokens.bySession[session.ID]
	tools.tokens.mu.Unlock()
	if !ok {
		t.Fatalf("missing live session binding for %s", session.ID)
	}
	return &approveFixture{hp: hp, rt: rt, svc: svc, tools: tools, inter: rt.Interactions(), clk: clk, session: session, binding: binding, rootDir: rootDir}
}

func (f *approveFixture) subscribeInteractions(t *testing.T) *Subscription {
	t.Helper()
	sub, err := f.rt.Subscribe(t.Context(), SubscribeParams{Principal: testAppPrincipal, Topic: TopicInteraction})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	return sub
}

// sendCanUseTool sends (or steers, once the turn runs) one message that
// makes the fake CLI emit a can_use_tool control request with the given id.
func (f *approveFixture) sendCanUseTool(t *testing.T, cmdID, requestID string) {
	t.Helper()
	if err := f.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: cmdID, SessionID: f.session.ID, Text: fakeCLICanUseTool + requestID}); err != nil {
		t.Fatal(err)
	}
}

func (f *approveFixture) steerCanUseTool(t *testing.T, cmdID, requestID string) {
	t.Helper()
	if err := f.svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: cmdID, SessionID: f.session.ID, Text: fakeCLICanUseTool + requestID}); err != nil {
		t.Fatal(err)
	}
}

// completeTurn ends the held turn the way the fake completes every plain
// message, and waits for the session to be ready again.
func (f *approveFixture) completeTurn(t *testing.T, cmdID string) {
	t.Helper()
	sub := f.stateSub(t)
	if err := f.svc.Steer(t.Context(), testAppPrincipal, VendorInput{CommandID: cmdID, SessionID: f.session.ID, Text: fakeTurnComplete}); err != nil {
		t.Fatal(err)
	}
	awaitSessionState(t, sub, f.session.ID, "ready")
}

func (f *approveFixture) stateSub(t *testing.T) *Subscription {
	t.Helper()
	sub, err := f.rt.Subscribe(t.Context(), SubscribeParams{Principal: testAppPrincipal, Topic: TopicVendorSessions})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(sub.Close)
	return sub
}

func (f *approveFixture) answerAllow(t *testing.T, cmdID, requestID string) {
	t.Helper()
	if _, err := f.inter.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: cmdID, Principal: testAppPrincipal, Incarnation: f.inter.Incarnation(),
		RequestID: requestID, Outcome: OutcomeAnswered, OptionID: approveOptionAllow,
	}); err != nil {
		t.Fatal(err)
	}
}

func (f *approveFixture) answerDeny(t *testing.T, cmdID, requestID, note string) {
	t.Helper()
	if _, err := f.inter.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: cmdID, Principal: testAppPrincipal, Incarnation: f.inter.Incarnation(),
		RequestID: requestID, Outcome: OutcomeDenied, Text: note,
	}); err != nil {
		t.Fatal(err)
	}
}

func (f *approveFixture) recordedDecisions(t *testing.T) []string {
	t.Helper()
	events, err := f.hp.vendorStore.EventsSince(t.Context(), f.session.ID, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	var decisions []string
	for i := range events {
		ev := &events[i]
		if ev.Type != vendorstore.ApprovalDecided {
			continue
		}
		rawMeta, mErr := json.Marshal(ev.Metadata)
		if mErr != nil {
			t.Fatal(mErr)
		}
		if strings.Contains(string(rawMeta), "plaintext-must-not-hit-metadata") || strings.Contains(string(rawMeta), "echo hi") {
			t.Fatalf("ApprovalDecided metadata leaked plaintext input: %s", rawMeta)
		}
		if ev.Metadata.ItemMetadata == nil || ev.Metadata.ItemMetadata.Decider != "user" {
			t.Fatalf("ApprovalDecided item metadata = %+v, want user decider", ev.Metadata.ItemMetadata)
		}
		decisions = append(decisions, ev.Metadata.ItemMetadata.Decision)
	}
	return decisions
}

// TestClaudeControlRelayRelaysVerbatimAndAnswersOnce pins the new approval
// surface end to end: the vendor's request reaches the user with its tool
// name and input verbatim, the user's allow resolves it exactly once, and a
// retried request is answered from the tombstone without a second ask.
func TestClaudeControlRelayRelaysVerbatimAndAnswersOnce(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	assertNoApproveToolOrPromptFlag(t, f)
	f.sendCanUseTool(t, "cc-allow-1", "req-cli-1")
	prompt := awaitRequested(t, sub)
	if prompt.Summary != toolLineTestName || prompt.Detail != `{"command":"echo hi","nested":[1,2]}` {
		t.Fatalf("relayed summary/detail = %q/%q, want the tool name and input verbatim", prompt.Summary, prompt.Detail)
	}
	if prompt.GrantScopeLabel != "" || prompt.Risk != "" || prompt.EnvTag != "" {
		t.Fatalf("relayed prompt carried Fugue policy metadata: %+v", prompt)
	}
	if diff := cmp.Diff([]string{OutcomeAnswered, OutcomeDenied}, prompt.OfferedOutcomes); diff != "" {
		t.Fatalf("offered outcomes (-want +got):\n%s", diff)
	}
	f.answerAllow(t, "cmd-cc-allow", prompt.RequestID)
	awaitActor(t, func() bool { return len(f.recordedDecisions(t)) == 1 })

	// The same request id again is a retry: the tombstone answers it and no
	// second prompt is created.
	f.steerCanUseTool(t, "cc-retry", "req-cli-1")
	f.completeTurn(t, "cc-complete")
	if pending, _, err := f.inter.ListPending(t.Context(), testAppPrincipal); err != nil || len(pending) != 0 {
		t.Fatalf("pending after retry = (%+v, %v), want 0", pending, err)
	}
	if got := len(f.recordedDecisions(t)); got != 1 {
		t.Fatalf("ApprovalDecided count after retry = %d, want 1", got)
	}
}

func TestClaudeControlSessionGrantRecordsTheUsersPick(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	f.sendCanUseTool(t, "cc-session-1", "req-cli-s1")
	prompt := awaitRequested(t, sub)
	found := false
	for _, view := range prompt.Options {
		if view.ID == claudeOptionAllowSession {
			found = true
		}
	}
	if !found {
		t.Fatalf("prompt options = %+v, want the session grant offerable", prompt.Options)
	}
	if _, err := f.inter.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: "cmd-cc-session", Principal: testAppPrincipal, Incarnation: f.inter.Incarnation(),
		RequestID: prompt.RequestID, Outcome: OutcomeAnswered, OptionID: claudeOptionAllowSession,
	}); err != nil {
		t.Fatal(err)
	}
	awaitActor(t, func() bool { return len(f.recordedDecisions(t)) == 1 })
	if diff := cmp.Diff([]string{claudeOptionAllowSession}, f.recordedDecisions(t)); diff != "" {
		t.Fatalf("recorded decisions (-want +got):\n%s", diff)
	}
}

// TestClaudeControlRelayDenyRecordsTheUsersDeny pins the deny leg end to
// end; the note itself travels verbatim into the vendor answer, pinned by
// translateClaudeRelayedOutcome and the adapter's answer shapes.
func TestClaudeControlRelayDenyRecordsTheUsersDeny(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	f.sendCanUseTool(t, "cc-deny-1", "req-cli-d1")
	prompt := awaitRequested(t, sub)
	f.answerDeny(t, "cmd-cc-deny", prompt.RequestID, "use workspace root instead")
	awaitActor(t, func() bool { return len(f.recordedDecisions(t)) == 1 })
	if diff := cmp.Diff([]string{approveOptionDeny}, f.recordedDecisions(t)); diff != "" {
		t.Fatalf("recorded decisions (-want +got):\n%s", diff)
	}
}

// TestClaudeControlIsNeverAutoAnsweredInAnyMode verifies the VR-05 rule in
// every approval mode: a vendor permission request is the user's to answer,
// whatever the session policy or grants allow for Fugue's own tools.
func TestClaudeControlIsNeverAutoAnsweredInAnyMode(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)

	snap, err := f.hp.vendorStore.Snapshot(t.Context(), f.session.ID)
	if err != nil {
		t.Fatal(err)
	}
	rev := snap.PolicyRevision
	for i, mode := range []string{vendorstore.ApprovalPlan, vendorstore.ApprovalAsk, vendorstore.ApprovalAuto, vendorstore.ApprovalFull} {
		if updErr := f.hp.vendorStore.UpdatePolicy(t.Context(), f.session.ID, rev, mode); updErr != nil {
			t.Fatal(updErr)
		}
		rev++
		// The turn is held; later asks arrive as steers of the same turn.
		// The ask must surface as a pending request for the user: a host
		// that auto-answers in any mode never creates one, and the spin
		// fails instead of waiting for an answer that never comes (VR-05).
		if i == 0 {
			f.sendCanUseTool(t, "cc-mode-0", "req-cli-m0")
		} else {
			f.steerCanUseTool(t, fmt.Sprintf("cc-mode-%d", i), fmt.Sprintf("req-cli-m%d", i))
		}
		var prompt *PendingInteractionView
		awaitActor(t, func() bool {
			pending, _, pErr := f.inter.ListPending(t.Context(), testAppPrincipal)
			if pErr != nil || len(pending) == 0 {
				return false
			}
			prompt = &pending[0]
			return true
		})
		if i%2 == 0 {
			f.answerAllow(t, "cmd-m-"+prompt.RequestID, prompt.RequestID)
		} else {
			f.answerDeny(t, "cmd-m-"+prompt.RequestID, prompt.RequestID, "not from this session")
		}
		awaitActor(t, func() bool { return len(f.recordedDecisions(t)) == i+1 })
	}
	if diff := cmp.Diff([]string{approveOptionAllow, approveOptionDeny, approveOptionAllow, approveOptionDeny}, f.recordedDecisions(t)); diff != "" {
		t.Fatalf("recorded ApprovalDecided decisions (-want +got):\n%s", diff)
	}
}

// TestClaudeControlOverTheDetailBoundFailsClosed pins the fail-closed rule:
// a subject too large to relay whole creates no request and decides nothing.
func TestClaudeControlOverTheDetailBoundFailsClosed(t *testing.T) {
	t.Parallel()
	f := newApproveFixture(t)
	sub := f.subscribeInteractions(t)

	if err := f.svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "cc-over-1", SessionID: f.session.ID, Text: fakeCLICanUseToolOversized}); err != nil {
		t.Fatal(err)
	}
	f.completeTurn(t, "cc-over-complete")
	if pending, _, err := f.inter.ListPending(t.Context(), testAppPrincipal); err != nil || len(pending) != 0 {
		t.Fatalf("ListPending = (%+v, %v), want 0 requests created", pending, err)
	}
	if ev, hasEv := sub.popEvent(); hasEv && ev.Type == EventInteractionRequested {
		t.Fatalf("unexpected interaction request for oversized detail: %+v", ev)
	}
	if got := len(f.recordedDecisions(t)); got != 0 {
		t.Fatalf("ApprovalDecided count = %d, want 0", got)
	}
}

// assertNoApproveToolOrPromptFlag pins the switch: the control channel is
// the approval surface, so the bridge lists no approve tool to the Claude
// session and the argv carries no prompt tool.
func assertNoApproveToolOrPromptFlag(t *testing.T, f *approveFixture) {
	t.Helper()
	argv, err := claude.BuildArgv(claude.DefaultBinary, &vendor.StartSpec{
		Bridge: vendor.Bridge{Binary: f.svc.bridge.Binary, Socket: f.svc.bridge.Socket},
	})
	if err != nil {
		t.Fatal(err)
	}
	joined := strings.Join(argv, "\x00")
	if strings.Contains(joined, "mcp__fugue__approve") {
		t.Fatalf("argv = %q, want no MCP permission prompt tool (the control channel asks instead)", argv)
	}
	listed, listErr := f.tools.List(t.Context(), f.binding)
	if listErr != nil {
		t.Fatal(listErr)
	}
	for _, view := range listed {
		if view.Name == decisionApprove {
			t.Fatalf("List = %+v, want no approve tool", listed)
		}
	}
	if _, callErr := f.tools.Call(t.Context(), f.binding, decisionApprove, []byte(`{"tool_name":"Bash","input":{},"tool_use_id":"tu-x"}`)); errcode.CodeOf(callErr) != errcode.NotFound {
		t.Fatalf("approve Call = %v, want not_found", callErr)
	}
}

// mustExe returns this test binary: the fake vendor CLI.
func mustExe(t *testing.T) string {
	t.Helper()
	exe, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	return exe
}

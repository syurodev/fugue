package app

import (
	"context"
	"log/slog"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	ctrlClaudeSession = "ctrl-claude-1"
	ctrlCodexSession  = "ctrl-codex-1"
	ctrlMCPPrimary    = "github"
	ctrlMCPOAuth      = "notion"
	ctrlLiveModel     = "claude-live-next"
	ctrlRedirectURL   = "https://auth.example.com/oauth?state=xyz12345"
	ctrlCallbackInput = "https://localhost:9999/cb?state=abc67890"
)

type controlsFakeSession struct {
	*pdSession
	mu           sync.Mutex
	model        string
	usage        vendor.ContextUsage
	mcpServers   []vendor.MCPServerStatus
	reconnected  []string
	toggled      []string
	authResult   vendor.MCPAuth
	callbackURLs []string
	stoppedTasks []string
	bgToolIDs    []string
	bgResult     bool
	cancelRes    vendor.InterruptReceipt
}

func newControlsFakeSession(id string, clk clock.Clock) *controlsFakeSession {
	return &controlsFakeSession{
		pdSession: newPDSession(id, clk, "", nil, nil),
		usage: vendor.ContextUsage{
			Model:        "claude-sonnet-4-6",
			UsedTokens:   4200,
			WindowTokens: 10000,
			Percentage:   42,
			Categories: []vendor.ContextUsageCategory{
				{Name: "System", Tokens: 1200},
				{Name: "Messages", Tokens: 3000, Deferred: true},
			},
			AutoCompactEnabled: true,
			AutoCompactAt:      8000,
		},
		mcpServers: []vendor.MCPServerStatus{
			{Name: ctrlMCPPrimary, Status: "connected"},
			{Name: ctrlMCPOAuth, Status: "needs-auth"},
		},
		authResult: vendor.MCPAuth{AuthURL: ctrlRedirectURL, CallbackExpected: true},
		bgResult:   true,
		cancelRes:  vendor.InterruptReceipt{Cancelled: []string{"q1"}, StillQueued: []string{"q2"}},
	}
}

func (s *controlsFakeSession) SetModel(_ context.Context, model string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.model = model
	return nil
}

func (s *controlsFakeSession) ReadContextUsage(context.Context) (vendor.ContextUsage, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.usage, nil
}

func (s *controlsFakeSession) ReadMCPStatus(context.Context) ([]vendor.MCPServerStatus, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]vendor.MCPServerStatus(nil), s.mcpServers...), nil
}

func (s *controlsFakeSession) ReconnectMCP(_ context.Context, name string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.reconnected = append(s.reconnected, name)
	return nil
}

func (s *controlsFakeSession) ToggleMCP(_ context.Context, name string, enabled bool) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if enabled {
		s.toggled = append(s.toggled, name+":on")
	} else {
		s.toggled = append(s.toggled, name+":off")
	}
	return nil
}

func (s *controlsFakeSession) AuthenticateMCP(_ context.Context, _ string) (vendor.MCPAuth, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.authResult, nil
}

func (s *controlsFakeSession) SubmitMCPOAuthCallbackURL(_ context.Context, _, callbackURL string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.callbackURLs = append(s.callbackURLs, callbackURL)
	return nil
}

func (s *controlsFakeSession) StopTask(_ context.Context, taskID string) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.stoppedTasks = append(s.stoppedTasks, taskID)
	return nil
}

func (s *controlsFakeSession) BackgroundTask(_ context.Context, toolUseID string) (bool, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.bgToolIDs = append(s.bgToolIDs, toolUseID)
	return s.bgResult, nil
}

func (s *controlsFakeSession) CancelQueuedTurn(_ context.Context, _ vendor.TurnRef) (vendor.InterruptReceipt, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.cancelRes, nil
}

type controlsAdapter struct {
	clk      clock.Clock
	cap      vendor.Capability
	full     bool
	sessions map[string]*controlsFakeSession
}

func (a *controlsAdapter) Probe(context.Context, vendor.AccountHome) (vendor.Probe, error) {
	return vendor.Probe{Version: "1", Login: vendor.LoginActive, Capability: a.cap}, nil
}

func (a *controlsAdapter) Capability() vendor.Capability { return a.cap }

func (a *controlsAdapter) Start(_ context.Context, spec *vendor.StartSpec) (vendor.Session, error) {
	if !a.full {
		return newPDSession(spec.SessionID, a.clk, "", nil, nil), nil
	}
	s := newControlsFakeSession(spec.SessionID, a.clk)
	a.sessions[spec.SessionID] = s
	return s, nil
}

func newControlsHarness(t *testing.T) (*VendorService, *controlsAdapter, *testutil.SyncBuffer) {
	t.Helper()
	f := newEmptySessionsFixture(t)
	logs := &testutil.SyncBuffer{}
	logger := slog.New(slog.NewTextHandler(logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	claudeAd := &controlsAdapter{
		clk:  f.clock,
		full: true,
		cap: vendor.Capability{
			LiveModelSwitch:       true,
			ContextUsage:          true,
			LiveMCPControl:        true,
			BackgroundTaskControl: true,
		},
		sessions: map[string]*controlsFakeSession{},
	}
	codexAd := &controlsAdapter{clk: f.clock}
	adapters := map[string]vendor.Adapter{VendorClaude: claudeAd, VendorCodex: codexAd}
	m, err := NewVendorSessions(t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service, Adapters: adapters, Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("ctrl-"), Logger: logger,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if closeErr := m.CloseAll(context.Background()); closeErr != nil {
			t.Errorf("CloseAll: %v", closeErr)
		}
	})
	svc := &VendorService{
		sessions: m, store: f.store, adapters: adapters, vault: f.vault, ids: ids.NewSequence("svc-ctrl-"),
		ops: newVendorOps(f.clock, func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		}),
		logger: logger,
	}
	for id, v := range map[string]string{ctrlClaudeSession: VendorClaude, ctrlCodexSession: VendorCodex} {
		if err = m.Start(t.Context(), &vendorstore.Session{
			ID: id, Vendor: v, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
			WorkspaceID: modeHarnessWorkspace, WorkspaceRoot: tRootMain,
		}, &vendor.StartSpec{SessionID: id}); err != nil {
			t.Fatal(err)
		}
	}
	return svc, claudeAd, logs
}

func TestVendorControlsModelAndContextUsage(t *testing.T) {
	t.Parallel()
	svc, _, _ := newControlsHarness(t)

	view, err := svc.SetModel(t.Context(), testAppPrincipal, &SetVendorSessionModel{
		CommandID: "m1", SessionID: ctrlClaudeSession, Model: ctrlLiveModel,
	})
	if err != nil || view.Model != ctrlLiveModel {
		t.Fatalf("SetModel = (%+v, %v), want %s", view, err, ctrlLiveModel)
	}

	usage, err := svc.ContextUsage(t.Context(), testAppPrincipal, ctrlClaudeSession)
	if err != nil || usage.UsedTokens != 4200 || len(usage.Categories) != 2 {
		t.Fatalf("ContextUsage = (%+v, %v)", usage, err)
	}
}

func TestVendorControlsMCPStatusAndToggle(t *testing.T) {
	t.Parallel()
	svc, claudeAd, _ := newControlsHarness(t)
	sess := claudeAd.sessions[ctrlClaudeSession]

	servers, err := svc.MCPStatus(t.Context(), testAppPrincipal, ctrlClaudeSession)
	if err != nil || len(servers) != 2 || servers[0].Name != ctrlMCPPrimary {
		t.Fatalf("MCPStatus = (%+v, %v)", servers, err)
	}
	if err = svc.ReconnectMCP(t.Context(), testAppPrincipal, &VendorMCPNameCommand{CommandID: "r1", SessionID: ctrlClaudeSession, Name: ctrlMCPPrimary}); err != nil {
		t.Fatalf("ReconnectMCP: %v", err)
	}
	if err = svc.ToggleMCP(t.Context(), testAppPrincipal, &VendorMCPToggleCommand{CommandID: "t1", SessionID: ctrlClaudeSession, Name: ctrlMCPPrimary, Enabled: false}); err != nil {
		t.Fatalf("ToggleMCP: %v", err)
	}

	sess.mu.Lock()
	defer sess.mu.Unlock()
	if len(sess.reconnected) != 1 || sess.reconnected[0] != ctrlMCPPrimary {
		t.Fatalf("reconnected = %v", sess.reconnected)
	}
	if len(sess.toggled) != 1 || sess.toggled[0] != ctrlMCPPrimary+":off" {
		t.Fatalf("toggled = %v", sess.toggled)
	}
}

func TestVendorControlsMCPOAuthSecretHygiene(t *testing.T) {
	t.Parallel()
	svc, claudeAd, logs := newControlsHarness(t)
	sess := claudeAd.sessions[ctrlClaudeSession]

	auth, err := svc.AuthenticateMCP(t.Context(), testAppPrincipal, &VendorMCPNameCommand{CommandID: "a1", SessionID: ctrlClaudeSession, Name: ctrlMCPOAuth})
	if err != nil || auth.AuthURL != ctrlRedirectURL || !auth.CallbackExpected {
		t.Fatalf("AuthenticateMCP = (%+v, %v)", auth, err)
	}
	if err = svc.SubmitMCPOAuthCallback(t.Context(), testAppPrincipal, &VendorMCPCallbackCommand{
		CommandID: "cb1", SessionID: ctrlClaudeSession, Name: ctrlMCPOAuth, CallbackURL: ctrlCallbackInput,
	}); err != nil {
		t.Fatalf("SubmitMCPOAuthCallback: %v", err)
	}

	sess.mu.Lock()
	defer sess.mu.Unlock()
	if len(sess.callbackURLs) != 1 || sess.callbackURLs[0] != ctrlCallbackInput {
		t.Fatalf("callbackURLs = %v", sess.callbackURLs)
	}
	logText := logs.String()
	if strings.Contains(logText, "xyz12345") || strings.Contains(logText, "abc67890") {
		t.Fatalf("OAuth URL leaked into logs: %s", logText)
	}
}

func TestVendorControlsTasksAndCancelQueued(t *testing.T) {
	t.Parallel()
	svc, _, _ := newControlsHarness(t)

	if err := svc.StopTask(t.Context(), testAppPrincipal, &VendorTaskCommand{CommandID: "st1", SessionID: ctrlClaudeSession, TaskID: "bg-1"}); err != nil {
		t.Fatalf("StopTask: %v", err)
	}
	bg, err := svc.BackgroundTask(t.Context(), testAppPrincipal, &VendorBackgroundTaskCommand{CommandID: "bg1", SessionID: ctrlClaudeSession, ToolUseID: "tool-1"})
	if err != nil || !bg {
		t.Fatalf("BackgroundTask = (%v, %v)", bg, err)
	}

	_, err = svc.CancelQueued(t.Context(), testAppPrincipal, &VendorStop{CommandID: "cq0", SessionID: ctrlClaudeSession})
	requireCode(t, err, errcode.VendorTurnNotActive)

	if err = svc.Send(t.Context(), testAppPrincipal, VendorInput{CommandID: "send1", SessionID: ctrlClaudeSession, Text: "hi"}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	receipt, err := svc.CancelQueued(t.Context(), testAppPrincipal, &VendorStop{CommandID: "cq1", SessionID: ctrlClaudeSession})
	if err != nil || len(receipt.Cancelled) != 1 || receipt.Cancelled[0] != "q1" {
		t.Fatalf("CancelQueued = (%+v, %v)", receipt, err)
	}
}

func TestVendorControlsUnsupportedOnCodex(t *testing.T) {
	t.Parallel()
	svc, _, _ := newControlsHarness(t)

	_, err := svc.SetModel(t.Context(), testAppPrincipal, &SetVendorSessionModel{CommandID: "cm1", SessionID: ctrlCodexSession, Model: "gpt-5"})
	requireCode(t, err, errcode.VendorUnsupported)
	_, err = svc.ContextUsage(t.Context(), testAppPrincipal, ctrlCodexSession)
	requireCode(t, err, errcode.VendorUnsupported)
	_, err = svc.MCPStatus(t.Context(), testAppPrincipal, ctrlCodexSession)
	requireCode(t, err, errcode.VendorUnsupported)
	err = svc.StopTask(t.Context(), testAppPrincipal, &VendorTaskCommand{CommandID: "cs1", SessionID: ctrlCodexSession, TaskID: "t1"})
	requireCode(t, err, errcode.VendorUnsupported)
}

func TestVendorSubagentObservationTally(t *testing.T) {
	t.Parallel()
	svc, claudeAd, _ := newControlsHarness(t)
	sess := claudeAd.sessions[ctrlClaudeSession]

	sess.observations <- vendor.Observation{
		Activity: &vendor.Activity{Name: "requesting", ThinkingTokens: 128},
		Subagent: &vendor.SubagentObservation{ParentItemID: "task-42", Events: 3},
	}
	testutil.Spin(t, "subagent tally on session view", func() bool {
		views, _, err := svc.List(t.Context(), testAppPrincipal)
		if err != nil {
			return false
		}
		for i := range views {
			if views[i].ID == ctrlClaudeSession && views[i].SubagentParentItemID == "task-42" && views[i].SubagentEvents == 3 {
				return true
			}
		}
		return false
	})
}

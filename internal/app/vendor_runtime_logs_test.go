package app

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	"github.com/syurodev/fugue/internal/interaction"
	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

type syncLogBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncLogBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	n, err := b.buf.Write(p)
	if err != nil {
		return n, fmt.Errorf("write log buffer: %w", err)
	}
	return n, nil
}

func (b *syncLogBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func writeFakeClaudeCLI(t *testing.T, dir string) string {
	t.Helper()
	bin := filepath.Join(dir, "claude")
	script := `#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "1.0.0"
  exit 0
fi
if [ "$1" = "auth" ] && [ "$2" = "status" ]; then
  echo '{"loggedIn":true}'
  exit 0
fi
echo '{"type":"system","subtype":"init","session_id":"123e4567-e89b-12d3-a456-426614174000"}'
echo 'fake-stderr-bytes' >&2
while IFS= read -r line; do
  case "$line" in
    *turn-for-approval*)
      sleep 2
      ;;
    *)
      echo '{"type":"mystery_event","payload":"ignored"}'
      echo '{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"text","text":"reply"}]}}'
      echo '{"type":"result","subtype":"success","session_id":"123e4567-e89b-12d3-a456-426614174000"}'
      ;;
  esac
done
`
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer closeRootBestEffort(root)
	f, err := root.OpenFile("claude", os.O_CREATE|os.O_WRONLY|os.O_TRUNC, 0o700)
	if err != nil {
		t.Fatal(err)
	}
	if _, wErr := f.WriteString(script); wErr != nil {
		closeFileBestEffort(f)
		t.Fatal(wErr)
	}
	if cErr := f.Close(); cErr != nil {
		t.Fatal(cErr)
	}
	return bin
}

func TestVendorRuntimeLogsMetadataOnlyAndNoPromptMarker(t *testing.T) {
	t.Parallel()
	const promptMarker = "MARKER_SECRET_PROMPT_XYZ"

	var logBuf syncLogBuffer
	logger := slog.New(redact.NewJSONHandler(&logBuf, slog.LevelDebug))
	f := newTranscriptFixture(t, nil)
	f.service.deps.Logger = logger

	bin := writeFakeClaudeCLI(t, t.TempDir())
	ad := claude.NewAdapter(
		[]string{testPATHEnv},
		claude.WithBinary(bin),
		claude.WithClock(f.clock),
		claude.WithIDs(ids.NewSequence("claude-")),
	)
	accounts := vendor.NewAccounts(f.clock, []vendor.AccountVendor{{Name: VendorClaude, DirectQuota: true}})
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapters: map[string]vendor.Adapter{VendorClaude: ad},
		Accounts: accounts, Vault: f.vault, Clock: f.clock,
		IDs: ids.NewSequence("item-"), Logger: logger,
	})
	t.Cleanup(func() {
		if closeErr := manager.CloseAll(context.WithoutCancel(t.Context())); closeErr != nil {
			t.Errorf("CloseAll: %v", closeErr)
		}
	})

	exerciseProbeAndAccountsLogs(t, f, accounts, ad, manager, logger)
	info := startAndRunLoggedTurn(t, manager, promptMarker)
	exerciseApprovalAndErrorLogs(t, f, manager, info.ID, logger)

	if closeErr := manager.Close(t.Context(), info.ID, vendor.CloseUserRequest); closeErr != nil {
		t.Fatalf("Close: %v", closeErr)
	}

	testutil.Spin(t, "process exit log", func() bool {
		return strings.Contains(logBuf.String(), `"vendor process exited"`)
	})

	rawLogs := logBuf.String()
	if strings.Contains(rawLogs, promptMarker) {
		t.Fatalf("prompt marker %q leaked into logs:\n%s", promptMarker, rawLogs)
	}
	assertRequiredRuntimeLogs(t, rawLogs, info.ID)
}

func exerciseProbeAndAccountsLogs(t *testing.T, f *transcriptFixture, accounts *vendor.Accounts, ad vendor.Adapter, manager *VendorSessions, logger *slog.Logger) {
	t.Helper()
	svc := &VendorService{
		sessions: manager, store: f.store,
		adapters: map[string]vendor.Adapter{VendorClaude: ad},
		vault:    f.vault, accounts: accounts, logger: logger,
	}
	if _, err := svc.Probe(t.Context(), string(KindApp), []string{VendorClaude}); err != nil {
		t.Fatalf("Probe: %v", err)
	}
	accSvc, err := newAccountsService(accounts, svc, f.hub, accountsServiceDeps{
		Clock: f.clock, IDs: ids.NewSequence("acc-"), Logger: logger,
		GoTask: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
	})
	if err != nil {
		t.Fatalf("newAccountsService: %v", err)
	}
	accounts.ObserveQuota(VendorClaude, &vendor.RateLimit{Windows: []vendor.Window{{Name: "5h", Utilization: 0.5}}})
	accSvc.publishLogin(LoginProgress{Vendor: VendorClaude, LoginID: "login-1", State: LoginStarted}, true)
}

func startAndRunLoggedTurn(t *testing.T, manager *VendorSessions, promptMarker string) *vendorstore.Session {
	t.Helper()
	info := &vendorstore.Session{
		ID: "sess-log-1", Vendor: VendorClaude,
		AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		WorkspaceID: testWorkspaceID, WorkspaceRoot: teamTestRootName,
	}
	if err := manager.Start(t.Context(), info, &vendor.StartSpec{SessionID: info.ID, Cwd: t.TempDir()}); err != nil {
		t.Fatalf("Start: %v", err)
	}
	turnDone := make(chan struct{}, 1)
	manager.turnCompletedHook = func(string) {
		select {
		case turnDone <- struct{}{}:
		default:
		}
	}
	if err := manager.Send(t.Context(), info.ID, vendor.Input{Text: "hello " + promptMarker, Origin: vendor.OriginUser}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	select {
	case <-turnDone:
	case <-t.Context().Done():
		t.Fatal("timed out waiting for turn completion")
	}
	return info
}

func exerciseApprovalAndErrorLogs(t *testing.T, f *transcriptFixture, manager *VendorSessions, sessionID string, logger *slog.Logger) {
	t.Helper()
	if err := manager.Send(t.Context(), sessionID, vendor.Input{Text: "turn-for-approval", Origin: vendor.OriginUser}); err != nil {
		t.Fatalf("Send 2: %v", err)
	}
	owner, err := interaction.NewOwner(&interaction.Config{Clock: f.clock, IDs: ids.NewSequence("req-")})
	if err != nil {
		t.Fatal(err)
	}
	interSvc, err := NewInteractionService(owner, f.hub, f.clock)
	if err != nil {
		t.Fatal(err)
	}
	tokens := newSessionTokens(ids.CryptoRandom{})
	_, binding, err := tokens.mintPending(&vendorstore.Session{ID: sessionID, Role: vendorSessionRole, Vendor: VendorClaude})
	if err != nil {
		t.Fatal(err)
	}
	tokens.commit(binding)
	tools := newSessionToolService(tokens, nil, f.store, interSvc, nil, ids.NewSequence("tool-"), manager)
	tools.logger = logger

	relayDone := make(chan struct{})
	relayReq := &vendor.ServerRequest{
		RequestID: "req-cli-log-1", TurnID: "turn-log-1", Kind: vendor.ServerRequestConfirm,
		Method: controlMethodCanUseTool, Summary: toolLineTestName, Detail: `{"command":"echo ok"}`,
		Options: []string{approveOptionAllow, approveOptionDeny},
	}
	supervise.Go(t.Context(), "test-approve", func(ctx context.Context) error {
		defer close(relayDone)
		tools.RelayServerRequest(ctx, sessionID, relayReq, callbackResolveSession{
			onResolve: func(vendor.Decision) {},
		})
		return nil
	})
	testutil.Spin(t, "pending approval", func() bool { return len(owner.Pending()) == 1 })
	pending := owner.Pending()
	if _, ansErr := interSvc.Answer(t.Context(), &AnswerInteractionCommand{
		CommandID: "cmd-ans-1", Principal: string(KindApp), Incarnation: interSvc.Incarnation(),
		RequestID: pending[0].RequestID, Outcome: OutcomeAnswered, OptionID: approveOptionAllow,
	}); ansErr != nil {
		t.Fatalf("Answer: %v", ansErr)
	}
	<-relayDone

	badManager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapters: map[string]vendor.Adapter{
			VendorClaude: claude.NewAdapter([]string{testPATHEnv}, claude.WithBinary("/nonexistent/claude-missing")),
		},
		Vault: f.vault, Clock: f.clock, IDs: ids.NewSequence("bad-"), Logger: logger,
	})
	if startErr := badManager.Start(t.Context(), &vendorstore.Session{ID: "sess-err-1", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole}, &vendor.StartSpec{SessionID: "sess-err-1"}); startErr == nil {
		t.Fatal("expected missing binary start error")
	}
}

func assertRequiredRuntimeLogs(t *testing.T, rawLogs, sessionID string) {
	t.Helper()
	requiredMsgs := []string{
		"vendor probe completed",
		"vendor session started",
		"vendor session stopped",
		"vendor process spawned",
		"vendor process exited",
		"vendor turn started",
		"vendor turn ended",
		"approval relayed",
		"approval answered",
		"vendor login progress",
		"vendor quota changed",
		"vendor unsupported event",
		"vendor adapter start failed",
		"transcript item committed",
		"vendor protocol frame",
	}
	seen := make(map[string]map[string]any)
	for _, line := range strings.Split(strings.TrimSpace(rawLogs), "\n") {
		if line == "" {
			continue
		}
		var rec map[string]any
		if err := json.Unmarshal([]byte(line), &rec); err != nil {
			t.Fatalf("invalid log JSON %q: %v", line, err)
		}
		if msg, ok := rec["msg"].(string); ok {
			if _, exists := seen[msg]; !exists {
				seen[msg] = rec
			}
		}
	}
	for _, msg := range requiredMsgs {
		if _, ok := seen[msg]; !ok {
			t.Errorf("missing required log event %q\nlogs:\n%s", msg, rawLogs)
		}
	}
	if exitRec, ok := seen["vendor process exited"]; ok && fmt.Sprint(exitRec["session_id"]) != sessionID {
		t.Errorf("process exit session_id = %v, want %s", exitRec["session_id"], sessionID)
	}
}

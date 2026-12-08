package app

import (
	"context"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

const (
	exitDiagVaultSecret = "vault-planted-secret-value-7788"
	exitDiagGitHubToken = "ghp_abcdefghijklmnopqrstuvwxyz0123456789"
)

// writeExitingClaudeCLI writes a fake claude that answers one prompt with a
// partial turn (an assistant message and no result), waits for the test to
// create the gate file next to it, writes a long stderr
// that ends with planted secret-looking values, and exits 1 by itself.
func writeExitingClaudeCLI(t *testing.T, dir string) string {
	t.Helper()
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
IFS= read -r line
echo '{"type":"assistant","message":{"id":"msg-1","role":"assistant","content":[{"type":"text","text":"partial"}]}}'
while [ ! -e "$(dirname "$0")/gate" ]; do sleep 0.02; done
i=0
while [ $i -lt 200 ]; do
  echo "OLD-NOISE-LINE-$i padding padding padding padding padding padding padding" >&2
  i=$((i+1))
done
echo "TypeError: cannot read deferred tool schema" >&2
echo "token ` + exitDiagGitHubToken + ` and ` + exitDiagVaultSecret + ` end" >&2
exit 1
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
	return filepath.Join(dir, "claude")
}

// TestVendorExitKeepsRedactedStderrTailAndRecordsVendorExit is the FUG-132
// evidence test: a vendor process that exits 1 by itself mid-turn keeps a
// bounded redacted stderr tail, records the vendor-exit reason (not host_stop),
// ends the turn as unknown (event-storage effect-unknown rules) and does not
// warn about closing stdin. Since FUG-195 the exit also records a confirmed
// stop proof — Close verified the tree empty — so the session may resume
// without restarting the host.
func TestVendorExitKeepsRedactedStderrTailAndRecordsVendorExit(t *testing.T) {
	t.Parallel()
	var logBuf testutil.SyncBuffer
	logger := slog.New(redact.NewJSONHandler(&logBuf, slog.LevelDebug))
	known := func(context.Context) ([]secrets.KnownValue, error) {
		return []secrets.KnownValue{{Value: redact.NewSecret(exitDiagVaultSecret), Kind: secrets.KindCredential}}, nil
	}
	f := newTranscriptFixture(t, known)
	f.service.deps.Logger = logger
	f.service.RefreshRedactor(t.Context())

	binDir := t.TempDir()
	ad := claude.NewAdapter(
		[]string{testPATHEnv},
		claude.WithBinary(writeExitingClaudeCLI(t, binDir)),
		claude.WithClock(f.clock),
		claude.WithIDs(ids.NewSequence("claude-")),
	)
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapters: map[string]vendor.Adapter{VendorClaude: ad},
		Accounts: vendor.NewAccounts(f.clock, []vendor.AccountVendor{{Name: VendorClaude, DirectQuota: true}}),
		Vault:    f.vault, Clock: f.clock, IDs: ids.NewSequence("item-"), Logger: logger,
	})
	t.Cleanup(func() {
		if err := manager.CloseAll(context.WithoutCancel(t.Context())); err != nil {
			t.Errorf("CloseAll: %v", err)
		}
	})

	info := &vendorstore.Session{
		ID: "sess-exit-1", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole,
		WorkspaceID: testWorkspaceID, WorkspaceRoot: teamTestRootName,
	}
	if err := manager.Start(t.Context(), info, &vendor.StartSpec{SessionID: info.ID, Cwd: t.TempDir()}); err != nil {
		t.Fatalf("Start: %v", err)
	}
	if err := manager.Send(t.Context(), info.ID, vendor.Input{Text: "go", Origin: vendor.OriginUser}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	testutil.Spin(t, "partial turn recorded", func() bool {
		items, err := f.store.Transcript(t.Context(), info.ID, 0, 100)
		return err == nil && len(items) >= 1
	})
	if err := os.WriteFile(filepath.Join(binDir, "gate"), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	testutil.Spin(t, "session closed after the vendor exit", func() bool {
		s, err := f.store.Snapshot(t.Context(), info.ID)
		return err == nil && s.State == vendorstore.StateClosed
	})

	assertExitRecorded(t, manager, f.store, info.ID)
	assertExitNotice(t, exitNoticeText(t, f.store, info.ID))
	// The stop is logged by the session's own goroutine, after the store shows
	// the session closed: wait for that line before reading the log.
	testutil.Spin(t, "vendor exit stop logged", func() bool {
		return strings.Contains(logBuf.String(), `"reason":"vendor_exit"`)
	})
	assertExitLogs(t, logBuf.String())
}

func assertExitRecorded(t *testing.T, manager *VendorSessions, store *vendorstore.Store, sessionID string) {
	t.Helper()
	s, err := store.Snapshot(t.Context(), sessionID)
	if err != nil {
		t.Fatal(err)
	}
	if s.CloseReason != "vendor_exit" {
		t.Errorf("close reason = %q, want vendor_exit", s.CloseReason)
	}
	if s.StopProof != vendorstore.StopProved {
		t.Errorf("stop proof = %q, want proved (FUG-195)", s.StopProof)
	}
	if code := manager.ResumeBlock(t.Context(), &s); code != "" {
		t.Errorf("resume block after the vendor exit = %q, want none (FUG-195)", code)
	}
	turns, err := store.SessionTurns(t.Context(), sessionID)
	if err != nil {
		t.Fatal(err)
	}
	if len(turns) != 1 || turns[0].Outcome != vendorstore.OutcomeUnknown {
		t.Errorf("turns = %+v, want one turn with outcome unknown", turns)
	}
}

func assertExitNotice(t *testing.T, text string) {
	t.Helper()
	for _, want := range []string{"exit code 1", `"ExitCode":1`, "TypeError: cannot read deferred tool schema"} {
		if !strings.Contains(text, want) {
			t.Errorf("notice %q lacks %q", text, want)
		}
	}
	for _, leaked := range []string{exitDiagVaultSecret, exitDiagGitHubToken, "OLD-NOISE-LINE-0 "} {
		if strings.Contains(text, leaked) {
			t.Errorf("notice leaks or keeps %q beyond the bounded tail", leaked)
		}
	}
	if len(text) > 8*1024 {
		t.Errorf("notice is %d bytes, want a bounded tail", len(text))
	}
}

func assertExitLogs(t *testing.T, logs string) {
	t.Helper()
	if strings.Contains(logs, "close stdin") {
		t.Errorf("closing stdin after the exit logged:\n%s", logs)
	}
	for _, leaked := range []string{exitDiagVaultSecret, exitDiagGitHubToken, "TypeError: cannot read"} {
		if strings.Contains(logs, leaked) {
			t.Errorf("logs contain stderr text %q", leaked)
		}
	}
	if !strings.Contains(logs, `"reason":"vendor_exit"`) || !strings.Contains(logs, `"exit_code":1`) {
		t.Errorf("session stop log lacks reason=vendor_exit and exit_code=1:\n%s", logs)
	}
	stopLine := ""
	for _, line := range strings.Split(logs, "\n") {
		if strings.Contains(line, `"reason":"vendor_exit"`) {
			stopLine = line
			break
		}
	}
	if !strings.Contains(stopLine, `"stop_proof":"proved"`) {
		t.Errorf("vendor_exit stop log lacks stop_proof=proved (FUG-195): %s", stopLine)
	}
}

func exitNoticeText(t *testing.T, store *vendorstore.Store, sessionID string) string {
	t.Helper()
	items, err := store.Transcript(t.Context(), sessionID, 0, 100)
	if err != nil {
		t.Fatal(err)
	}
	for i := range items {
		if items[i].Kind != vendorstore.KindNotice || items[i].Metadata.Code != "vendor_exit" {
			continue
		}
		_, content, readErr := store.ReadItem(t.Context(), sessionID, items[i].ID)
		if readErr != nil {
			t.Fatal(readErr)
		}
		return string(content)
	}
	t.Fatal("no vendor_exit notice in the transcript")
	return ""
}

package app

import (
	"context"
	"encoding/json"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/ids"
	"github.com/syurodev/fugue/internal/platform/redact"
	"github.com/syurodev/fugue/internal/process"
	"github.com/syurodev/fugue/internal/secrets"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/vendor"
	"github.com/syurodev/fugue/internal/vendoradapter/claude"
	"github.com/syurodev/fugue/internal/vendorstore"
)

func readRootFile(t *testing.T, dir, name string) []byte {
	t.Helper()
	root, err := os.OpenRoot(dir)
	if err != nil {
		t.Fatal(err)
	}
	defer closeRootBestEffort(root)
	f, err := root.Open(name)
	if err != nil {
		t.Fatal(err)
	}
	defer closeFileBestEffort(f)
	raw, err := io.ReadAll(f)
	if err != nil {
		t.Fatal(err)
	}
	return raw
}

func TestVendorTraceOffByDefaultCreatesNoDir(t *testing.T) {
	t.Parallel()
	dataDir := t.TempDir()
	f := newTranscriptFixture(t, nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapter: actorTestAdapter{session: session},
		Vault:   f.vault, Clock: f.clock, IDs: ids.NewSequence("item-"),
		DataDir: dataDir, VendorTrace: false,
	})
	info := &vendorstore.Session{ID: "sess-off-1", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole}
	if err := manager.Start(t.Context(), info, &vendor.StartSpec{SessionID: info.ID}); err != nil {
		t.Fatal(err)
	}
	if err := manager.CloseAll(t.Context()); err != nil {
		t.Fatal(err)
	}
	traceDir := filepath.Join(dataDir, "logs", vendorTraceDirName)
	if _, err := os.Stat(traceDir); !os.IsNotExist(err) {
		t.Fatalf("trace dir %s exists or unexpected stat err: %v", traceDir, err)
	}
}

func TestVendorTraceOnWritesStreamsMasksSecretAndSets0600(t *testing.T) {
	t.Parallel()
	const vaultSecret = "vault-secret-canary-98765"
	dataDir := t.TempDir()
	f := newTranscriptFixture(t, func(context.Context) ([]secrets.KnownValue, error) {
		return []secrets.KnownValue{{Key: "MY_API_KEY", Kind: "vault", Value: redact.NewSecret(vaultSecret)}}, nil
	})
	f.service.RefreshRedactor(t.Context())

	bin := writeFakeClaudeCLI(t, t.TempDir())
	ad := claude.NewAdapter(
		[]string{testPATHEnv},
		claude.WithBinary(bin), claude.WithClock(f.clock), claude.WithIDs(ids.NewSequence("claude-")),
	)
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapters: map[string]vendor.Adapter{VendorClaude: ad},
		Vault:    f.vault, Clock: f.clock, IDs: ids.NewSequence("item-"),
		DataDir: dataDir, VendorTrace: true,
	})
	info := &vendorstore.Session{ID: "sess-trace-1", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole}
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
	if err := manager.Send(t.Context(), info.ID, vendor.Input{Text: "use token " + vaultSecret + " raw_keep_me", Origin: vendor.OriginUser}); err != nil {
		t.Fatalf("Send: %v", err)
	}
	select {
	case <-turnDone:
	case <-t.Context().Done():
		t.Fatal("timed out waiting for turn completion")
	}
	if err := manager.Close(t.Context(), info.ID, vendor.CloseUserRequest); err != nil {
		t.Fatalf("Close: %v", err)
	}

	traceDir := filepath.Join(dataDir, "logs", vendorTraceDirName)
	assertTracePermissions(t, traceDir, info.ID+".jsonl")
	assertTraceContents(t, traceDir, info.ID, vaultSecret)
}

func assertTracePermissions(t *testing.T, traceDir, fileName string) {
	t.Helper()
	dirInfo, err := os.Stat(traceDir)
	if err != nil {
		t.Fatalf("stat traceDir: %v", err)
	}
	if dirInfo.Mode().Perm() != 0o700 {
		t.Fatalf("traceDir mode = %o, want 0700", dirInfo.Mode().Perm())
	}
	fileInfo, err := os.Stat(filepath.Join(traceDir, fileName))
	if err != nil {
		t.Fatalf("stat tracePath: %v", err)
	}
	if fileInfo.Mode().Perm() != 0o600 {
		t.Fatalf("tracePath mode = %o, want 0600", fileInfo.Mode().Perm())
	}
}

func assertTraceContents(t *testing.T, traceDir, sessionID, vaultSecret string) {
	t.Helper()
	text := string(readRootFile(t, traceDir, sessionID+".jsonl"))
	if strings.Contains(text, vaultSecret) {
		t.Fatalf("vault secret leaked into trace:\n%s", text)
	}
	if !strings.Contains(text, "[secret:vault]") {
		t.Fatalf("expected masked [secret:vault] in trace:\n%s", text)
	}
	if !strings.Contains(text, "raw_keep_me") {
		t.Fatalf("expected raw non-secret content in trace:\n%s", text)
	}
	streams := make(map[string]bool)
	for _, line := range strings.Split(strings.TrimSpace(text), "\n") {
		var entry vendorTraceLine
		if err := json.Unmarshal([]byte(line), &entry); err != nil {
			t.Fatalf("unmarshal trace line %q: %v", line, err)
		}
		if entry.SessionID != sessionID || entry.Vendor != VendorClaude || entry.Time == "" {
			t.Fatalf("unexpected trace entry metadata: %+v", entry)
		}
		streams[entry.Stream] = true
	}
	for _, want := range []string{"stdin", "stdout", "stderr"} {
		if !streams[want] {
			t.Errorf("missing stream %q in trace:\n%s", want, text)
		}
	}
}

func TestVendorTraceCapAndRotation(t *testing.T) {
	t.Parallel()
	dataDir := t.TempDir()
	tap := newVendorTraceTap(t.Context(), dataDir, "sess-cap", VendorClaude, nil, nil, nil, nil, 220, 20)
	for i := range 10 {
		tap.Tap(process.StreamStdout, []byte(strings.Repeat("x", 60)+string(rune('0'+i))))
	}
	tap.Close()

	traceDir := filepath.Join(dataDir, "logs", vendorTraceDirName)
	raw := readRootFile(t, traceDir, "sess-cap.jsonl")
	lines := strings.Split(strings.TrimSpace(string(raw)), "\n")
	if len(lines) < 2 || len(lines) >= 10 {
		t.Fatalf("expected capped lines (2..9), got %d:\n%s", len(lines), string(raw))
	}
	var last vendorTraceLine
	if err := json.Unmarshal([]byte(lines[len(lines)-1]), &last); err != nil {
		t.Fatal(err)
	}
	if !last.Truncated || last.Data != "truncated" {
		t.Fatalf("last line = %+v, want truncated=true", last)
	}

	seedOldTraceFiles(t, traceDir, 21)
	tap2 := newVendorTraceTap(t.Context(), dataDir, "sess-newest", VendorClaude, nil, nil, nil, nil, 0, 20)
	tap2.Tap(process.StreamStdin, []byte(`{"hi":1}`))
	tap2.Close()

	entries, err := os.ReadDir(traceDir)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 20 {
		t.Fatalf("trace dir has %d files, want 20", len(entries))
	}
	if _, statErr := os.Stat(filepath.Join(traceDir, "sess-newest.jsonl")); statErr != nil {
		t.Fatalf("newest trace missing: %v", statErr)
	}
}

func seedOldTraceFiles(t *testing.T, traceDir string, count int) {
	t.Helper()
	baseTime := time.Date(2026, 11, 1, 0, 0, 0, 0, time.UTC)
	for i := range count {
		name := filepath.Join(traceDir, "old-"+string(rune('a'+i))+".jsonl")
		if err := os.WriteFile(name, []byte("{}\n"), 0o600); err != nil {
			t.Fatal(err)
		}
		mt := baseTime.Add(time.Duration(i) * time.Minute)
		if err := os.Chtimes(name, mt, mt); err != nil {
			t.Fatal(err)
		}
	}
}

func TestVendorTraceWriteErrorDoesNotFailSession(t *testing.T) {
	t.Parallel()
	dataDir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dataDir, "logs"), []byte("blocker"), 0o600); err != nil {
		t.Fatal(err)
	}

	var logBuf testutil.SyncBuffer
	logger := slog.New(redact.NewJSONHandler(&logBuf, slog.LevelWarn))
	f := newTranscriptFixture(t, nil)
	session := newActorTestSession()
	manager := mustNewVendorSessions(t, t.Context(), &VendorSessionDeps{
		Store: f.store, Transcripts: f.service,
		Adapter: actorTestAdapter{session: session},
		Vault:   f.vault, Clock: f.clock, IDs: ids.NewSequence("item-"),
		Logger: logger, DataDir: dataDir, VendorTrace: true,
	})
	info := &vendorstore.Session{ID: "sess-err-trace", Vendor: VendorClaude, AccountID: vendorDefaultAccount, Role: vendorSessionRole}
	if err := manager.Start(t.Context(), info, &vendor.StartSpec{SessionID: info.ID}); err != nil {
		t.Fatalf("Start failed on trace error: %v", err)
	}
	if err := manager.Send(t.Context(), info.ID, vendor.Input{Text: "hello", Origin: vendor.OriginUser}); err != nil {
		t.Fatalf("Send failed on trace error: %v", err)
	}
	if err := manager.CloseAll(t.Context()); err != nil {
		t.Fatalf("CloseAll failed: %v", err)
	}
	if !strings.Contains(logBuf.String(), "vendor trace write failed; disabling trace for session") {
		t.Fatalf("expected trace write error warning in logs, got:\n%s", logBuf.String())
	}
}

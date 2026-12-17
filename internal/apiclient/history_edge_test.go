package apiclient

import (
	"bytes"
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

func testHistoryOutcomesIsolationAndLockedVault(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	cctx, cancel := context.WithCancel(t.Context())
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		cancel()
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	if err := f.svc.Send(cctx, &SendInput{
		WorkspaceID: "ws-a",
		InlineRequest: &Request{
			Schema: 1, Name: "CancelReq", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Log("canceled send completed before cancel propagation")
	}
	f.clk.Advance(time.Millisecond)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-a",
		InlineRequest: &Request{
			Schema: 1, Name: "ErrReq", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://127.0.0.1:1"},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Fatal("expected error send to fail")
	}

	cancelSum, okCancel := findHistorySummaryByName(t, f, "ws-a", "CancelReq")
	errSum, okErr := findHistorySummaryByName(t, f, "ws-a", "ErrReq")
	if !okCancel || !okErr {
		t.Fatalf("missing entries: cancel=%v err=%v", okCancel, okErr)
	}
	if cancelSum.Outcome != HistoryOutcomeCanceled || errSum.Outcome != HistoryOutcomeError {
		t.Fatalf("unexpected outcomes: cancel=%q err=%q", cancelSum.Outcome, errSum.Outcome)
	}
	assertWorkspaceIsolationAndVaultLock(t, f, errSum.HistoryID)
}

func assertWorkspaceIsolationAndVaultLock(t *testing.T, f *historyFixture, histID string) {
	t.Helper()
	listB, err := f.svc.ListHistory(t.Context(), "ws-b", 10, 0)
	if err != nil || len(listB.Entries) != 0 {
		t.Fatalf("ListHistory(ws-b) = (%+v, %v), want empty", listB, err)
	}
	if _, gerr := f.svc.GetHistoryEntry(t.Context(), "ws-b", histID); errcode.CodeOf(gerr) != errcode.APIClientNotFound {
		t.Fatalf("cross-workspace GetHistoryEntry code = %v, want not_found", errcode.CodeOf(gerr))
	}

	f.vault.Lock()
	lockedList, err := f.svc.ListHistory(t.Context(), "ws-a", 10, 0)
	if err != nil || len(lockedList.Entries) != 2 {
		t.Fatalf("ListHistory while locked = (%+v, %v)", lockedList, err)
	}
	assertLockedSummariesHidden(t, lockedList.Entries)
	if _, gerr := f.svc.GetHistoryEntry(t.Context(), "ws-a", histID); errcode.CodeOf(gerr) != errcode.APIClientVaultLocked {
		t.Fatalf("GetHistoryEntry while locked code = %v, want vault_locked", errcode.CodeOf(gerr))
	}
	if _, cerr := f.svc.ClearHistory(t.Context(), "ws-a"); errcode.CodeOf(cerr) != errcode.APIClientVaultLocked {
		t.Fatalf("ClearHistory while locked code = %v, want vault_locked", errcode.CodeOf(cerr))
	}
	cheapvault.Unlock(t, f.vault)
	deleted, err := f.svc.ClearHistory(t.Context(), "ws-a")
	if err != nil || deleted != 2 {
		t.Fatalf("ClearHistory = (%d, %v), want (2, nil)", deleted, err)
	}
}

func assertLockedSummariesHidden(t *testing.T, entries []HistorySummary) {
	t.Helper()
	for i := range entries {
		e := &entries[i]
		if !e.DetailsSealed || e.DisplayURL != "" || e.RequestName != "" || e.EnvName != "" || e.EnvLabel != "" {
			t.Fatalf("locked summary leaked sealed fields: %+v", *e)
		}
	}
}

func testHistoryRetentionLimits(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	seedHistoryRows(t, f.db, "ws-ret", f.clk.Now(), 2005)
	oldTS := f.clk.Now().Add(-(HistoryMaxAge + time.Hour)).UnixMilli()
	if _, err := f.db.ExecContext(t.Context(),
		`INSERT INTO apiclient_history (history_id, workspace_id, started_at, outcome, key_id, sealed_summary, sealed_body) VALUES (?, ?, ?, ?, ?, ?, ?)`,
		"0000-expired", "ws-ret", oldTS, HistoryOutcomeDone, historyKeyID, []byte("s"), []byte("b")); err != nil {
		t.Fatalf("insert expired row: %v", err)
	}
	if err := pruneHistory(t.Context(), f.db, "ws-ret", f.clk.Now()); err != nil {
		t.Fatalf("pruneHistory: %v", err)
	}
	var count int
	if err := f.db.QueryRowContext(t.Context(), `SELECT COUNT(*) FROM apiclient_history WHERE workspace_id = ?`, "ws-ret").Scan(&count); err != nil {
		t.Fatalf("count: %v", err)
	}
	if count != HistoryMaxEntries {
		t.Fatalf("count after prune = %d, want %d", count, HistoryMaxEntries)
	}
	var expiredCount int
	if err := f.db.QueryRowContext(t.Context(), `SELECT COUNT(*) FROM apiclient_history WHERE history_id = '0000-expired'`).Scan(&expiredCount); err != nil {
		t.Fatalf("expired count: %v", err)
	}
	if expiredCount != 0 {
		t.Fatalf("expired row survived prune")
	}
}

func testHistoryLargeRequestAndOverflow(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	reqBody := strings.Repeat("R", MaxHistoryRequestBodyBytes+4096)
	respBody := strings.Repeat("B", MaxHistoryBodyBytes)
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write([]byte(respBody)); werr != nil {
			t.Errorf("write large resp: %v", werr)
		}
	}))
	defer srv.Close()

	f.files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: dev\n"
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-large", EnvironmentName: testEnvDev,
		InlineRequest: &Request{
			Schema: 1, Name: "LargeBoth", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{
				Method: http.MethodPost, URL: srv.URL,
				Body: &Body{Kind: BodyText, Text: reqBody},
			},
		},
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("Send LargeBoth: %v", err)
	}

	sum, found := findHistorySummaryByName(t, f, "ws-large", "LargeBoth")
	if !found {
		t.Fatal("LargeBoth entry not found")
	}
	entry, err := f.svc.GetHistoryEntry(t.Context(), "ws-large", sum.HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry LargeBoth: %v", err)
	}
	if !entry.RequestBodyTruncated {
		t.Fatal("expected RequestBodyTruncated=true")
	}
	if ht, ok := httpTargetOf(&entry.Request); !ok || ht.Body == nil || len(ht.Body.Text) > MaxHistoryRequestBodyBytes {
		t.Fatalf("unexpected stored request body len")
	}
	if len(entry.ResponseBody) == 0 {
		t.Fatal("expected non-empty response body")
	}

	// Verify gunzipIfCompressed rejects payloads above MaxHistoryUncompressedBytes.
	oversized, gzErr := gzipBytes(bytes.Repeat([]byte("Z"), MaxHistoryUncompressedBytes+64))
	if gzErr != nil {
		t.Fatalf("gzipBytes: %v", gzErr)
	}
	if _, err := gunzipIfCompressed(oversized); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("gunzipIfCompressed overflow code = %v, want limit_exceeded", errcode.CodeOf(err))
	}
}

func testHistoryTimeoutPreExchangeAndLockedSend(t *testing.T) {
	t.Helper()
	testHistoryTimeoutOutcome(t)
	testHistoryPreExchangeAndLocked(t)
}

func testHistoryTimeoutOutcome(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	unblock := make(chan struct{})
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		<-unblock
		w.WriteHeader(http.StatusOK)
	}))
	defer func() {
		close(unblock)
		srv.Close()
	}()
	done := make(chan error, 1)
	task := supervise.Go(t.Context(), "test-history-timeout", func(ctx context.Context) error {
		done <- f.svc.Send(ctx, &SendInput{
			WorkspaceID: "ws-edge",
			InlineRequest: &Request{
				Schema: 1, Name: "TimeoutReq", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{
					Method: http.MethodGet, URL: srv.URL,
					Settings: &HTTPSettings{TimeoutSeconds: 1},
				},
			},
		}, func(ExchangeEvent) error { return nil })
		return nil
	})
	var sendErr error
	testutil.Spin(t, "history timeout send", func() bool {
		select {
		case sendErr = <-done:
			return true
		default:
			f.clk.Advance(500 * time.Millisecond)
			return false
		}
	})
	if errcode.CodeOf(sendErr) != errcode.APIClientTimeout {
		t.Fatalf("timeout Send err = %v, want apiclient.timeout", sendErr)
	}
	if err := task.Wait(); err != nil {
		t.Fatalf("task.Wait: %v", err)
	}
	toSum, okTO := findHistorySummaryByName(t, f, "ws-edge", "TimeoutReq")
	if !okTO || toSum.Outcome != HistoryOutcomeError || toSum.ErrorCode != string(errcode.APIClientTimeout) {
		t.Fatalf("timeout summary = (found=%v, %+v)", okTO, toSum)
	}
}

func testHistoryPreExchangeAndLocked(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-edge", Caller: CallerAgent,
		InlineRequest: &Request{
			Schema: 1, Name: "PreExchangeErr", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://127.0.0.1:80"},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Fatal("expected agent send to loopback to fail")
	}
	preSum, okPre := findHistorySummaryByName(t, f, "ws-edge", "PreExchangeErr")
	if !okPre || preSum.Outcome != HistoryOutcomeError {
		t.Fatalf("pre-exchange summary = (found=%v, %+v)", okPre, preSum)
	}

	f.vault.Lock()
	f.clk.Advance(time.Millisecond)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-locked-send",
		InlineRequest: &Request{
			Schema: 1, Name: "LockedSend", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://127.0.0.1:1"},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Fatal("expected send to fail")
	}
	lockedList, err := f.svc.ListHistory(t.Context(), "ws-locked-send", 10, 0)
	if err != nil || len(lockedList.Entries) != 0 {
		t.Fatalf("expected 0 entries while vault locked, got %+v (%v)", lockedList, err)
	}
	if !strings.Contains(f.logs.String(), string(errcode.APIClientVaultLocked)) {
		t.Fatalf("expected vault_locked info log, got %q", f.logs.String())
	}
}

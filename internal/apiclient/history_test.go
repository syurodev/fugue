package apiclient

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"net"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	"github.com/syurodev/fugue/internal/testutil/migrateddb"
	"github.com/syurodev/fugue/internal/vault"
)

type historyFixture struct {
	t     *testing.T
	db    *sql.DB
	vault *vault.Service
	clk   *clock.Fake
	files *memFiles
	sec   *countingSecretPort
	bind  *fakeBindingStore
	svc   *Service
}

func newHistoryFixture(t *testing.T) *historyFixture {
	t.Helper()
	dbPath := migrateddb.Write(t, filepath.Join(t.TempDir(), "history.db"))
	db, err := storage.Open(t.Context(), dbPath)
	if err != nil {
		t.Fatalf("storage.Open: %v", err)
	}
	t.Cleanup(func() {
		if cerr := db.Close(); cerr != nil {
			t.Errorf("close db: %v", cerr)
		}
	})

	clk := clock.NewFake(time.Date(2026, 12, 16, 10, 0, 0, 0, time.UTC))
	v := cheapvault.Unlocked(t)
	files := newMemFiles()
	sec := &countingSecretPort{values: map[string]string{}}
	bind := newFakeBindingStore()
	res := &fakeResolver{answers: [][]net.IPAddr{{{IP: net.ParseIP("93.184.216.34")}}}}

	svc, err := New(&Options{
		Files:          files,
		Secrets:        sec,
		SecretBindings: bind,
		Resolver:       res,
		DB:             db,
		Vault:          v,
		Go: func(name string, fn func(context.Context) error) *supervise.Task {
			return supervise.Go(t.Context(), name, fn)
		},
		Clock: clk,
	})
	if err != nil {
		t.Fatalf("apiclient.New: %v", err)
	}
	t.Cleanup(svc.Close)

	return &historyFixture{
		t: t, db: db, vault: v, clk: clk, files: files, sec: sec, bind: bind, svc: svc,
	}
}

func TestAPIE12SealedHistoryNoSecretsAndLimits(t *testing.T) {
	t.Parallel()
	t.Run("sealed_echoed_secret_and_truncation", func(t *testing.T) {
		t.Parallel()
		testHistoryEchoedSecretAndTruncation(t)
	})
	t.Run("outcomes_workspace_isolation_and_locked_vault", func(t *testing.T) {
		t.Parallel()
		testHistoryOutcomesIsolationAndLockedVault(t)
	})
	t.Run("retention_age_and_count_limits", func(t *testing.T) {
		t.Parallel()
		testHistoryRetentionLimits(t)
	})
}

func testHistoryEchoedSecretAndTruncation(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	const planted = "sk-planted-sentinel-history-987654"
	f.sec.values["api_tok"] = planted

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/big" {
			w.Header().Set("Content-Type", "text/plain")
			w.WriteHeader(http.StatusOK)
			if _, werr := w.Write(bytes.Repeat([]byte("A"), MaxHistoryBodyBytes+512)); werr != nil {
				t.Errorf("write big: %v", werr)
			}
			return
		}
		w.Header().Set("X-Echo", planted)
		w.Header().Set("Authorization", "Bearer "+planted)
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write([]byte("echo=" + planted)); werr != nil {
			t.Errorf("write echo: %v", werr)
		}
	}))
	defer srv.Close()

	seedHistoryEchoRequest(t, f, srv.URL)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Path: ".fugue/api/get.request.yaml", EnvironmentName: testEnvDev,
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("Send: %v", err)
	}

	assertNoPlantedSecretInHistoryDB(t, f.db, testWSID, planted)
	assertEchoEntryRedacted(t, f, planted)
	assertBigBodyTruncatedInHistory(t, f, srv.URL)
}

func seedHistoryEchoRequest(t *testing.T, f *historyFixture, baseURL string) {
	t.Helper()
	f.files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: dev\nvariables:\n  - name: api_token\n    secret: true\n    secret_ref: api_tok\n    secret_scope: workspace\n"
	f.files.data[".fugue/api/get.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000001\nname: Get Echo\nprotocol: http\ntarget:\n  method: GET\n  url: " + baseURL + "/echo\n  query:\n    - key: q\n      value: \"{{api_token}}\"\nauth:\n  type: bearer\n  token: \"{{api_token}}\"\n"
	if err := f.svc.ApproveSecretBinding(t.Context(), &SecretBinding{
		WorkspaceID: testWSID, EnvironmentName: testEnvDev, VariableName: "api_token",
		SecretRef: "api_tok", SecretScope: "workspace",
	}); err != nil {
		t.Fatalf("ApproveSecretBinding: %v", err)
	}
}

func assertEchoEntryRedacted(t *testing.T, f *historyFixture, planted string) {
	t.Helper()
	listing, err := f.svc.ListHistory(t.Context(), testWSID, 10, 0)
	if err != nil || len(listing.Entries) != 1 {
		t.Fatalf("ListHistory = (%+v, %v)", listing, err)
	}
	if listing.Entries[0].Outcome != HistoryOutcomeDone || listing.Entries[0].StatusCode != http.StatusOK {
		t.Fatalf("unexpected summary: %+v", listing.Entries[0])
	}
	entry, err := f.svc.GetHistoryEntry(t.Context(), testWSID, listing.Entries[0].HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry: %v", err)
	}
	if entry.Request.Auth == nil || entry.Request.Auth.Token != "{{api_token}}" {
		t.Fatalf("expected un-substituted token placeholder, got %+v", entry.Request.Auth)
	}
	if strings.Contains(string(entry.ResponseBody), planted) {
		t.Fatal("planted sentinel leaked into history response body")
	}
	for _, h := range entry.ResponseHeaders {
		if strings.Contains(h.Value, planted) {
			t.Fatalf("planted sentinel leaked into response header %s", h.Key)
		}
	}
}

func assertBigBodyTruncatedInHistory(t *testing.T, f *historyFixture, baseURL string) {
	t.Helper()
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID,
		InlineRequest: &Request{
			Schema: 1, Name: "Big", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: baseURL + "/big"},
		},
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("Send /big: %v", err)
	}
	listing, err := f.svc.ListHistory(t.Context(), testWSID, 10, 0)
	if err != nil || len(listing.Entries) != 2 {
		t.Fatalf("ListHistory after /big = (%+v, %v)", listing, err)
	}
	bigEntry, err := f.svc.GetHistoryEntry(t.Context(), testWSID, listing.Entries[0].HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry /big: %v", err)
	}
	if !bigEntry.ResponseBodyTruncated || len(bigEntry.ResponseBody) > MaxHistoryBodyBytes {
		t.Fatalf("big body = (len=%d, truncated=%v)", len(bigEntry.ResponseBody), bigEntry.ResponseBodyTruncated)
	}
}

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
			Schema: 1, Name: "Cancel", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Log("canceled send completed before cancel propagation")
	}
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-a",
		InlineRequest: &Request{
			Schema: 1, Name: "Err", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "http://127.0.0.1:1"},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Fatal("expected error send to fail")
	}

	listA, err := f.svc.ListHistory(t.Context(), "ws-a", 10, 0)
	if err != nil || len(listA.Entries) != 2 {
		t.Fatalf("ListHistory(ws-a) = (%+v, %v)", listA, err)
	}
	outcomes := []string{listA.Entries[0].Outcome, listA.Entries[1].Outcome}
	if !cmp.Equal(outcomes, []string{HistoryOutcomeError, HistoryOutcomeCanceled}) &&
		!cmp.Equal(outcomes, []string{HistoryOutcomeCanceled, HistoryOutcomeError}) {
		t.Fatalf("unexpected outcomes: %v", outcomes)
	}
	assertWorkspaceIsolationAndVaultLock(t, f, listA.Entries[0].HistoryID)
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

func testHistoryRetentionLimits(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	seedHistoryRows(t, f.db, "ws-ret", f.clk.Now(), 2005)
	oldTS := f.clk.Now().Add(-(HistoryMaxAge + time.Hour)).UnixMilli()
	if _, err := f.db.ExecContext(t.Context(),
		`INSERT INTO apiclient_history (history_id, workspace_id, outcome, started_at, key_id, sealed_body) VALUES (?, ?, ?, ?, ?, ?)`,
		"0000-expired", "ws-ret", HistoryOutcomeDone, oldTS, historyKeyID, []byte("x")); err != nil {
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

func assertNoPlantedSecretInHistoryDB(t *testing.T, db *sql.DB, wsID, planted string) {
	t.Helper()
	rows, err := db.QueryContext(t.Context(), `SELECT history_id, request_name, display_url, env_name, env_label, sealed_body FROM apiclient_history WHERE workspace_id = ?`, wsID)
	if err != nil {
		t.Fatalf("query raw history: %v", err)
	}
	defer func() {
		if cerr := rows.Close(); cerr != nil {
			t.Errorf("close raw history rows: %v", cerr)
		}
	}()
	for rows.Next() {
		var id, name, dispURL, envName, envLabel string
		var sealed []byte
		if err := rows.Scan(&id, &name, &dispURL, &envName, &envLabel, &sealed); err != nil {
			t.Fatalf("scan raw history: %v", err)
		}
		for _, field := range []string{id, name, dispURL, envName, envLabel, string(sealed)} {
			if strings.Contains(field, planted) {
				t.Fatal("planted secret sentinel found in raw history DB row")
			}
		}
	}
	if err := rows.Err(); err != nil {
		t.Fatalf("iterate raw history: %v", err)
	}
}

func seedHistoryRows(t *testing.T, db *sql.DB, wsID string, now time.Time, n int) {
	t.Helper()
	tx, err := db.BeginTx(t.Context(), nil)
	if err != nil {
		t.Fatalf("BeginTx: %v", err)
	}
	defer func() {
		if rerr := tx.Rollback(); rerr != nil && !errors.Is(rerr, sql.ErrTxDone) {
			t.Errorf("rollback seed tx: %v", rerr)
		}
	}()
	stmt, err := tx.PrepareContext(t.Context(), `INSERT INTO apiclient_history (history_id, workspace_id, outcome, started_at, key_id, sealed_body) VALUES (?, ?, ?, ?, ?, ?)`)
	if err != nil {
		t.Fatalf("PrepareContext: %v", err)
	}
	defer func() {
		if cerr := stmt.Close(); cerr != nil {
			t.Errorf("close seed stmt: %v", cerr)
		}
	}()
	for i := range n {
		id := "hist-" + strconv.Itoa(10000+i)
		ts := now.Add(-time.Duration(n-i) * time.Second).UnixMilli()
		if _, err := stmt.ExecContext(t.Context(), id, wsID, HistoryOutcomeDone, ts, historyKeyID, []byte("sealed")); err != nil {
			t.Fatalf("insert seed row %d: %v", i, err)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatalf("Commit: %v", err)
	}
}

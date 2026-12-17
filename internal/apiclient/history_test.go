package apiclient

import (
	"bytes"
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"log/slog"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/storage"
	"github.com/syurodev/fugue/internal/testutil"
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
	logs  *testutil.SyncBuffer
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
	logs := &testutil.SyncBuffer{}

	svc, err := New(&Options{
		Files:          files,
		Secrets:        sec,
		SecretBindings: bind,
		Resolver:       res,
		DB:             db,
		Vault:          v,
		Logger:         slog.New(slog.NewTextHandler(logs, nil)),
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
		t: t, db: db, vault: v, clk: clk, files: files, sec: sec, bind: bind, svc: svc, logs: logs,
	}
}

func TestAPIE12SealedHistoryNoSecretsAndLimits(t *testing.T) {
	t.Parallel()
	t.Run("sealed_echoed_secret_forms_cookies_and_truncation", func(t *testing.T) {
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
	t.Run("large_request_plus_response_and_overflow_guard", func(t *testing.T) {
		t.Parallel()
		testHistoryLargeRequestAndOverflow(t)
	})
	t.Run("timeout_preexchange_and_locked_send", func(t *testing.T) {
		t.Parallel()
		testHistoryTimeoutPreExchangeAndLockedSend(t)
	})
	t.Run("corrupt_and_foreign_rows_isolated_binary_and_utf8_boundaries", func(t *testing.T) {
		t.Parallel()
		testHistoryCorruptRowsBinaryUTF8AndBoundaries(t)
	})
	t.Run("n1_recorder_defense_in_depth", func(t *testing.T) {
		t.Parallel()
		testHistoryN1RecorderDefenseInDepth(t)
	})
}

func testHistoryN1RecorderDefenseInDepth(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	pw := curlTestSecret("l2rec")
	rawURL := "http:{{e}}//" + "alice:" + pw + "@127.0.0.1:8080/x"
	plan := &sendPlan{
		req: Request{
			Schema: 1, Name: "N1Bypass", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: rawURL},
		},
		ht:      HTTPTarget{Method: http.MethodGet, URL: rawURL},
		display: DisplayView{Method: http.MethodGet, URL: rawURL},
	}
	col := newHistoryCollector(f.clk.Now().UTC(), "ws-l2", "", plan, NewRedactor(nil))
	f.svc.recordExchangeHistory(t.Context(), col, nil, errcode.New(errcode.APIClientInvalid, "err "+pw))
	sum, ok := findHistorySummaryByName(t, f, "ws-l2", "N1Bypass")
	if !ok {
		t.Fatal("N1Bypass summary not found")
	}
	if strings.Contains(sum.DisplayURL, pw) {
		t.Fatalf("summary DisplayURL leaked password: %q", sum.DisplayURL)
	}
	entry, err := f.svc.GetHistoryEntry(t.Context(), "ws-l2", sum.HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry: %v", err)
	}
	if ht, _ := httpTargetOf(&entry.Request); strings.Contains(ht.URL, pw) || strings.Contains(ht.URL, "alice:") {
		t.Fatalf("sealed body Request.URL leaked userinfo/password: %q", ht.URL)
	}
	if strings.Contains(entry.ErrorMessage, pw) {
		t.Fatalf("sealed body ErrorMessage leaked password: %q", entry.ErrorMessage)
	}
}

func runtimeSentinel(tag string) string {
	return "sent+" + tag + "/=&\"-" + strings.Repeat("9", 8)
}

func testHistoryEchoedSecretAndTruncation(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	planted := runtimeSentinel("hist-echo")
	cookieSecret := runtimeSentinel("cookie-val")
	f.sec.values["api_tok"] = planted

	srv := newHistoryEchoServer(t, planted, cookieSecret)
	defer srv.Close()

	seedHistoryEchoRequest(t, f, srv.URL)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: testWSID, Path: ".fugue/api/get.request.yaml", EnvironmentName: testEnvDev,
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("Send: %v", err)
	}

	assertPlainColumnsContainNoMetadata(t, f.db, testWSID, planted, "secret-path-seg", "Get Echo Secret", "env-secret-label")
	assertEchoEntryRedacted(t, f, planted, cookieSecret)

	f.clk.Advance(time.Millisecond)
	assertBigBodyTruncatedInHistory(t, f, srv.URL)
}

func newHistoryEchoServer(t *testing.T, planted, cookieSecret string) *httptest.Server {
	t.Helper()
	return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/big" {
			w.Header().Set("Content-Type", "text/plain")
			w.WriteHeader(http.StatusOK)
			if _, werr := w.Write(bytes.Repeat([]byte("A"), MaxHistoryBodyBytes+512)); werr != nil {
				t.Errorf("write big: %v", werr)
			}
			return
		}
		b64 := base64.StdEncoding.EncodeToString([]byte(planted))
		jsonEsc, jerr := json.Marshal(planted + "/slash")
		if jerr != nil {
			t.Errorf("json.Marshal: %v", jerr)
		}
		payload := strings.Join([]string{
			planted, url.QueryEscape(planted), string(jsonEsc), b64,
		}, "|")
		w.Header().Set("X-Echo", planted)
		w.Header().Set("Authorization", "Bearer "+planted)
		w.Header().Add("Set-Cookie", "sid="+cookieSecret+"; Path=/; HttpOnly")
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write([]byte("echo=" + payload)); werr != nil {
			t.Errorf("write echo: %v", werr)
		}
	}))
}

func seedHistoryEchoRequest(t *testing.T, f *historyFixture, baseURL string) {
	t.Helper()
	f.files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: env-secret-label\nvariables:\n  - name: api_token\n    secret: true\n    secret_ref: api_tok\n    secret_scope: workspace\n  - name: cookie_hdr\n    value: \"session=plain-cookie-secret-val\"\n"
	f.files.data[".fugue/api/get.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000001\nname: Get Echo Secret\nprotocol: http\ntarget:\n  method: GET\n  url: " + baseURL + "/secret-path-seg\n  headers:\n    - key: Cookie\n      value: \"{{cookie_hdr}}\"\n  query:\n    - key: q\n      value: \"{{api_token}}\"\nauth:\n  type: bearer\n  token: \"{{api_token}}\"\n"
	if err := f.svc.ApproveSecretBinding(t.Context(), &SecretBinding{
		WorkspaceID: testWSID, EnvironmentName: testEnvDev, VariableName: "api_token",
		SecretRef: "api_tok", SecretScope: "workspace",
	}); err != nil {
		t.Fatalf("ApproveSecretBinding: %v", err)
	}
}

func assertEchoEntryRedacted(t *testing.T, f *historyFixture, planted, cookieSecret string) {
	t.Helper()
	sum, found := findHistorySummaryByName(t, f, testWSID, "Get Echo Secret")
	if !found || sum.Outcome != HistoryOutcomeDone || sum.StatusCode != http.StatusOK {
		t.Fatalf("unexpected summary: found=%v sum=%+v", found, sum)
	}
	entry, err := f.svc.GetHistoryEntry(t.Context(), testWSID, sum.HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry: %v", err)
	}
	if entry.Request.Auth == nil || entry.Request.Auth.Token != "{{api_token}}" {
		t.Fatalf("expected un-substituted token placeholder, got %+v", entry.Request.Auth)
	}
	assertNoSentinelInUnsealedEntry(t, &entry, planted, cookieSecret)
	assertCookieNamesOnlyInHistory(t, &entry, cookieSecret)
}

func assertNoSentinelInUnsealedEntry(t *testing.T, entry *HistoryEntry, planted, cookieSecret string) {
	t.Helper()
	b64 := base64.StdEncoding.EncodeToString([]byte(planted))
	jsonRaw, jerr := json.Marshal(planted)
	if jerr != nil {
		t.Fatalf("json.Marshal: %v", jerr)
	}
	jsonInner := string(jsonRaw[1 : len(jsonRaw)-1])
	needles := []string{planted, url.QueryEscape(planted), jsonInner, b64, cookieSecret, "plain-cookie-secret-val"}
	fields := collectAllEntryStrings(entry)
	for _, f := range fields {
		for _, n := range needles {
			if strings.Contains(f, n) {
				t.Fatalf("secret form %q leaked into unsealed history field", n)
			}
		}
	}
}

func collectAllEntryStrings(entry *HistoryEntry) []string {
	fields := make([]string, 0, 12+len(entry.RequestHeaders)+len(entry.ResponseHeaders)+len(entry.RedirectChain))
	fields = append(fields,
		entry.Summary.RequestName, entry.Summary.EnvLabel, entry.Summary.EnvName,
		entry.Summary.DisplayURL, entry.Summary.RequestPath,
		entry.Request.Name, entry.Request.Description,
		entry.StatusText, entry.ErrorMessage, string(entry.ResponseBody), entry.SavedPath,
	)
	if ht, ok := httpTargetOf(&entry.Request); ok {
		fields = append(fields, ht.URL)
		if ht.Body != nil {
			fields = append(fields, ht.Body.Text)
		}
	}
	for _, h := range entry.RequestHeaders {
		fields = append(fields, h.Value)
	}
	for _, h := range entry.ResponseHeaders {
		fields = append(fields, h.Value)
	}
	for _, hop := range entry.RedirectChain {
		fields = append(fields, hop.URL)
	}
	return fields
}

func assertCookieNamesOnlyInHistory(t *testing.T, entry *HistoryEntry, cookieSecret string) {
	t.Helper()
	var sawSetCookie bool
	for _, h := range entry.ResponseHeaders {
		if strings.EqualFold(h.Key, "Set-Cookie") {
			sawSetCookie = true
			if !strings.HasPrefix(h.Value, "sid=") || strings.Contains(h.Value, cookieSecret) {
				t.Fatalf("Set-Cookie in history = %q, want name-only sid=[redacted]", h.Value)
			}
		}
	}
	if !sawSetCookie {
		t.Fatal("expected Set-Cookie header in history")
	}
	for _, h := range entry.RequestHeaders {
		if strings.EqualFold(h.Key, "Cookie") && strings.Contains(h.Value, "plain-cookie-secret-val") {
			t.Fatalf("Cookie value leaked into history: %q", h.Value)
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
	sum, found := findHistorySummaryByName(t, f, testWSID, "Big")
	if !found {
		t.Fatal("Big history entry not found")
	}
	bigEntry, err := f.svc.GetHistoryEntry(t.Context(), testWSID, sum.HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry /big: %v", err)
	}
	if !bigEntry.ResponseBodyTruncated || len(bigEntry.ResponseBody) > MaxHistoryBodyBytes {
		t.Fatalf("big body = (len=%d, truncated=%v)", len(bigEntry.ResponseBody), bigEntry.ResponseBodyTruncated)
	}
}

func findHistorySummaryByName(t *testing.T, f *historyFixture, wsID, name string) (HistorySummary, bool) {
	t.Helper()
	listing, err := f.svc.ListHistory(t.Context(), wsID, 50, 0)
	if err != nil {
		t.Fatalf("ListHistory: %v", err)
	}
	for i := range listing.Entries {
		if listing.Entries[i].RequestName == name {
			return listing.Entries[i], true
		}
	}
	return HistorySummary{}, false
}

func assertPlainColumnsContainNoMetadata(t *testing.T, db *sql.DB, wsID string, needles ...string) {
	t.Helper()
	rows, err := db.QueryContext(t.Context(), `SELECT * FROM apiclient_history WHERE workspace_id = ?`, wsID)
	if err != nil {
		t.Fatalf("query plain history: %v", err)
	}
	defer func() {
		if cerr := rows.Close(); cerr != nil {
			t.Errorf("close plain history rows: %v", cerr)
		}
	}()
	cols, err := rows.Columns()
	if err != nil {
		t.Fatalf("rows.Columns: %v", err)
	}
	for rows.Next() {
		assertPlainRowHasNoNeedle(t, rows, cols, needles)
	}
	if err := rows.Err(); err != nil {
		t.Fatalf("iterate plain history: %v", err)
	}
}

func assertPlainRowHasNoNeedle(t *testing.T, rows *sql.Rows, colNames, needles []string) {
	t.Helper()
	vals := make([]sql.NullString, len(colNames))
	ptrs := make([]any, len(colNames))
	for i := range vals {
		ptrs[i] = &vals[i]
	}
	if err := rows.Scan(ptrs...); err != nil {
		t.Fatalf("scan plain history: %v", err)
	}
	for i, name := range colNames {
		if name == "sealed_summary" || name == "sealed_body" {
			continue
		}
		for _, n := range needles {
			if strings.Contains(vals[i].String, n) {
				t.Fatalf("plain column %s (%q) leaked sensitive metadata %q", name, vals[i].String, n)
			}
		}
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
	stmt, err := tx.PrepareContext(t.Context(),
		`INSERT INTO apiclient_history (history_id, workspace_id, started_at, outcome, key_id, sealed_summary, sealed_body) VALUES (?, ?, ?, ?, ?, ?, ?)`)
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
		if _, err := stmt.ExecContext(t.Context(), id, wsID, ts, HistoryOutcomeDone, historyKeyID, []byte("s"), []byte("b")); err != nil {
			t.Fatalf("insert seed row %d: %v", i, err)
		}
	}
	if err := tx.Commit(); err != nil {
		t.Fatalf("Commit: %v", err)
	}
}

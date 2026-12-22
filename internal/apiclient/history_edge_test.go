package apiclient

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
	"github.com/syurodev/fugue/internal/testutil"
	"github.com/syurodev/fugue/internal/testutil/cheapvault"
)

func testHistoryOutcomesIsolationAndLockedVault(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	cctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		cancel()
		<-r.Context().Done()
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
			Target: &HTTPTarget{Method: http.MethodGet, URL: testUnreachableURL},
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
	srv := newUploadReadingServer(t, len(reqBody), respBody)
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

// newUploadReadingServer answers respBody after it has read the whole upload. An upload over the 256 KiB
// net/http reads for a handler that ignores it would make the server close with bytes unread, and the TCP reset
// drops whatever of the response the client has not read yet.
func newUploadReadingServer(t *testing.T, uploadLen int, respBody string) *httptest.Server {
	t.Helper()
	return httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if n, err := io.Copy(io.Discard, r.Body); err != nil || n != int64(uploadLen) {
			t.Errorf("read upload: %d bytes, %v; want %d", n, err, uploadLen)
		}
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write([]byte(respBody)); werr != nil {
			t.Errorf("write large resp: %v", werr)
		}
	}))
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
			Target: &HTTPTarget{Method: http.MethodGet, URL: testUnreachableURL},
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

func testHistoryCorruptRowsBinaryUTF8AndBoundaries(t *testing.T) {
	t.Helper()
	testHistoryCorruptAndForeignRows(t)
	testHistoryHTMLBinaryAndUTF8Cut(t)
	testHistoryExactSizeBoundaries(t)
}

const testUnreachableURL = "http://127.0.0.1:1"

func testHistoryCorruptAndForeignRows(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-mix",
		InlineRequest: &Request{
			Schema: 1, Name: "GoodRow", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: testUnreachableURL},
		},
	}, func(ExchangeEvent) error { return nil }); err == nil {
		t.Fatal("expected error send")
	}
	foreignSum, err := f.vault.SealRecord(historySummaryBinding("other-ws", "id-foreign"), []byte(`{"request_name":"x"}`))
	if err != nil {
		t.Fatalf("SealRecord foreign: %v", err)
	}
	insertRawHistorySummaryRow(t, f, "000-corrupt", []byte("not-a-valid-envelope"))
	insertRawHistorySummaryRow(t, f, "001-foreign", foreignSum)

	listing, err := f.svc.ListHistory(t.Context(), "ws-mix", 10, 0)
	if err != nil || len(listing.Entries) != 3 {
		t.Fatalf("ListHistory(ws-mix) = (%+v, %v), want 3 entries", listing, err)
	}
	assertCorruptAndForeignSummaries(t, listing.Entries)
}

func insertRawHistorySummaryRow(t *testing.T, f *historyFixture, id string, sum []byte) {
	t.Helper()
	if _, err := f.db.ExecContext(t.Context(),
		`INSERT INTO apiclient_history (history_id, workspace_id, started_at, outcome, key_id, sealed_summary, sealed_body) VALUES (?, ?, ?, ?, ?, ?, ?)`,
		id, "ws-mix", f.clk.Now().Add(-time.Minute).UnixMilli(), HistoryOutcomeError, historyKeyID, sum, []byte("b")); err != nil {
		t.Fatalf("insert %s: %v", id, err)
	}
}

func assertCorruptAndForeignSummaries(t *testing.T, entries []HistorySummary) {
	t.Helper()
	var (
		goodFound   bool
		sealedCount int
	)
	for i := range entries {
		e := &entries[i]
		if e.RequestName == "GoodRow" && !e.DetailsSealed {
			goodFound = true
		} else if e.DetailsSealed {
			sealedCount++
		}
	}
	if !goodFound || sealedCount != 2 {
		t.Fatalf("expected 1 good + 2 sealed rows, got good=%v sealed=%d", goodFound, sealedCount)
	}
}

func testHistoryHTMLBinaryAndUTF8Cut(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	// L-a: HTML-heavy (<>&) 1 MiB response + 256 KiB request body preserves full response.
	htmlResp := strings.Repeat("<tag>&", MaxHistoryBodyBytes/6)
	reqBody := strings.Repeat("Q", MaxHistoryRequestBodyBytes)
	f.files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: dev\n"
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/bin" {
			w.WriteHeader(http.StatusOK)
			if _, werr := w.Write([]byte{0xff, 0xfe, 0x00, 0x80, 'o', 'k'}); werr != nil {
				t.Errorf("write bin: %v", werr)
			}
			return
		}
		w.WriteHeader(http.StatusOK)
		if _, werr := w.Write([]byte(htmlResp)); werr != nil {
			t.Errorf("write html: %v", werr)
		}
	}))
	defer srv.Close()

	const testHTMLWS = "ws-html"
	if err := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: testHTMLWS, EnvironmentName: testEnvDev,
		InlineRequest: &Request{
			Schema: 1, Name: "HTMLHeavy", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodPost, URL: srv.URL + "/html", Body: &Body{Kind: BodyText, Text: reqBody}},
		},
	}, func(ExchangeEvent) error { return nil }); err != nil {
		t.Fatalf("Send HTMLHeavy: %v", err)
	}
	sum, ok := findHistorySummaryByName(t, f, testHTMLWS, "HTMLHeavy")
	if !ok {
		t.Fatal("HTMLHeavy not found")
	}
	entry, err := f.svc.GetHistoryEntry(t.Context(), testHTMLWS, sum.HistoryID)
	if err != nil || len(entry.ResponseBody) != len(htmlResp) {
		t.Fatalf("HTMLHeavy len=%d want %d (err=%v)", len(entry.ResponseBody), len(htmlResp), err)
	}

	// L-a: non-UTF-8 binary response is lossless.
	f.clk.Advance(time.Millisecond)
	if sendErr := f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: testHTMLWS, EnvironmentName: testEnvDev,
		InlineRequest: &Request{
			Schema: 1, Name: "BinResp", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: srv.URL + "/bin"},
		},
	}, func(ExchangeEvent) error { return nil }); sendErr != nil {
		t.Fatalf("Send BinResp: %v", sendErr)
	}
	binSum, _ := findHistorySummaryByName(t, f, testHTMLWS, "BinResp")
	binEntry, err := f.svc.GetHistoryEntry(t.Context(), testHTMLWS, binSum.HistoryID)
	if err != nil || !bytes.Equal(binEntry.ResponseBody, []byte{0xff, 0xfe, 0x00, 0x80, 'o', 'k'}) {
		t.Fatalf("BinResp = (%x, %v)", binEntry.ResponseBody, err)
	}

	testHistoryEuroUTF8AndPreExchange(t, f, testHTMLWS)
}

func testHistoryEuroUTF8AndPreExchange(t *testing.T, f *historyFixture, wsID string) {
	t.Helper()
	// L-b: trimUTF8 never exceeds MaxHistoryBodyBytes on multi-byte rune boundary.
	utfStr := strings.Repeat("é", MaxHistoryBodyBytes/2+5)
	trimmed := trimUTF8(utfStr, MaxHistoryBodyBytes)
	if len(trimmed) > MaxHistoryBodyBytes {
		t.Fatalf("trimUTF8 len = %d > %d", len(trimmed), MaxHistoryBodyBytes)
	}

	// S-1: > 1 MiB of 3-byte € runes cut mid-rune at capture stays UTF-8 text (not base64).
	f.clk.Advance(time.Millisecond)
	euroCol := newHistoryCollector(f.clk.Now().UTC(), wsID, "", &sendPlan{
		req: Request{Schema: 1, Name: "EuroCut", Protocol: ProtocolHTTP},
		ht:  HTTPTarget{Method: http.MethodGet, URL: "https://x.example"},
	}, NewRedactor(nil))
	euroCol.observeReceived(&ReceivedEvent{IsHead: true, StatusCode: 200})
	euroCol.observeReceived(&ReceivedEvent{Chunk: []byte(strings.Repeat("€", MaxHistoryBodyBytes/3+10))})
	euroBody := euroCol.buildHistoryBody()
	if euroBody.ResponseBodyBase64 != "" || !utf8.ValidString(euroBody.ResponseBody) || !euroBody.ResponseBodyTruncated {
		t.Fatalf("expected valid UTF-8 text (no b64) for mid-rune € cut: b64=%d valid=%v trunc=%v", len(euroBody.ResponseBodyBase64), utf8.ValidString(euroBody.ResponseBody), euroBody.ResponseBodyTruncated)
	}

	// H-1: recordPreExchangeError with //user:pass@host never stores pass in sealed summary, body, or error message.
	f.clk.Advance(time.Millisecond)
	preSecret := curlTestSecret("preex")
	preURL := "//alice:" + preSecret + "@x.example/x"
	prePlan := &sendPlan{
		req:     Request{Schema: 1, Name: "PreUInfo", Protocol: ProtocolHTTP, Target: &HTTPTarget{Method: http.MethodGet, URL: preURL}},
		ht:      HTTPTarget{Method: http.MethodGet, URL: preURL},
		display: DisplayView{Method: http.MethodGet, URL: preURL},
	}
	f.svc.recordPreExchangeError(t.Context(), &SendInput{WorkspaceID: wsID}, prePlan, errcode.New(errcode.APIClientInvalid, "bad "+preSecret))
	preSum, okPre := findHistorySummaryByName(t, f, wsID, "PreUInfo")
	if !okPre || strings.Contains(preSum.DisplayURL, preSecret) {
		t.Fatalf("pre-exchange summary leaked userinfo secret: ok=%v url=%q", okPre, preSum.DisplayURL)
	}
	preEntry, err := f.svc.GetHistoryEntry(t.Context(), wsID, preSum.HistoryID)
	if err != nil {
		t.Fatalf("GetHistoryEntry PreUInfo: %v", err)
	}
	if ht, _ := httpTargetOf(&preEntry.Request); strings.Contains(ht.URL, preSecret) {
		t.Fatalf("pre-exchange body leaked userinfo secret: %q", ht.URL)
	}
	if strings.Contains(preEntry.ErrorMessage, preSecret) {
		t.Fatalf("pre-exchange error message leaked userinfo secret: %q", preEntry.ErrorMessage)
	}
}

func binarySearchIncompressibleLimit(t *testing.T) int {
	t.Helper()
	lo, hi := 500_000, MaxHistoryBodyBytes
	for lo < hi {
		mid := (lo + hi + 1) / 2
		b := historyBody{ResponseBody: makeIncompressibleASCII(mid)}
		raw, err := marshalNoEscapeHTML(&b)
		if err != nil {
			t.Fatalf("marshalNoEscapeHTML(%d): %v", mid, err)
		}
		gz, err := gzipBytes(raw)
		if err != nil {
			t.Fatalf("gzipBytes(%d): %v", mid, err)
		}
		if len(gz) <= maxSealedHistoryPlaintext {
			lo = mid
		} else {
			hi = mid - 1
		}
	}
	return lo
}

func testHistoryExactSizeBoundaries(t *testing.T) {
	t.Helper()
	// L-h + S-3: deterministic binary search on incompressible SHA-256 fixture so
	// encoded gzip sits right at maxSealedHistoryPlaintext (990,000 B) without
	// truncation, and +200 bytes triggers shrinkage.
	lo := binarySearchIncompressibleLimit(t)
	fitBody := historyBody{ResponseBody: makeIncompressibleASCII(lo)}
	fitGZ, err := encodeHistoryBody(&fitBody)
	if err != nil || len(fitGZ) > maxSealedHistoryPlaintext || fitBody.ResponseBodyTruncated {
		t.Fatalf("exact fit len=%d gz=%d trunc=%v err=%v", lo, len(fitGZ), fitBody.ResponseBodyTruncated, err)
	}
	overBody := historyBody{ResponseBody: makeIncompressibleASCII(lo + 200)}
	overGZ, err := encodeHistoryBody(&overBody)
	if err != nil || len(overGZ) > maxSealedHistoryPlaintext || !overBody.ResponseBodyTruncated {
		t.Fatalf("over fit+200 gz=%d trunc=%v err=%v", len(overGZ), overBody.ResponseBodyTruncated, err)
	}

	exactBuf := []byte(makeIncompressibleASCII(MaxHistoryUncompressedBytes))
	exactGZ, err := gzipBytes(exactBuf)
	if err != nil {
		t.Fatalf("gzipBytes exact: %v", err)
	}
	got, err := gunzipIfCompressed(exactGZ)
	if err != nil || len(got) != MaxHistoryUncompressedBytes {
		t.Fatalf("gunzipIfCompressed exact = (len=%d, err=%v)", len(got), err)
	}
	overUncompGZ, err := gzipBytes(append(exactBuf, 'x'))
	if err != nil {
		t.Fatalf("gzipBytes over: %v", err)
	}
	if _, uerr := gunzipIfCompressed(overUncompGZ); errcode.CodeOf(uerr) != errcode.APIClientLimitExceeded {
		t.Fatalf("gunzipIfCompressed +1 code = %v, want limit_exceeded", errcode.CodeOf(uerr))
	}
}

func makeIncompressibleASCII(n int) string {
	out := make([]byte, n)
	var ctr [8]byte
	for off := 0; off < n; off += 32 {
		binary.LittleEndian.PutUint64(ctr[:], uint64(off))
		sum := sha256.Sum256(ctr[:])
		for i := 0; i < 32 && off+i < n; i++ {
			out[off+i] = ' ' + (sum[i] % 95)
		}
	}
	return string(out)
}

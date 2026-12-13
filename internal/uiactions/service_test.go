package uiactions

import (
	"encoding/json"
	"errors"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestUIAE04ItemOfAnotherWorkspaceIsRefused(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	// item-b lives in workspace B; a session of workspace A cannot open it, and
	// a deleted item answers the same.
	_, err := f.svc.Open(t.Context(), sessA1, screenForm, "item-b")
	wantCode(t, err, CodeItemNotVisible, "")
	f.clk.Advance(RateWindow)
	_, err = f.svc.Open(t.Context(), sessA1, screenForm, "deleted-item")
	wantCode(t, err, CodeItemNotVisible, "")
	if len(f.windows.payloads(wsA))+len(f.windows.payloads(wsB)) != 0 {
		t.Fatal("a refused open reached a window")
	}
	// The same item opens for a session of its own workspace.
	wantStatus(t, StatusDelivered, "open in the item's workspace")(f.svc.Open(t.Context(), sessB1, screenForm, "item-b"))
}

func TestUIAE04RequestsGoOnlyToTheSessionsWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	if _, err := f.svc.Open(t.Context(), sessA1, "test.list", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := f.svc.Prefill(t.Context(), sessB1, screenForm, Draft{fName: "for b"}); err != nil {
		t.Fatal(err)
	}
	a, b := f.windows.payloads(wsA), f.windows.payloads(wsB)
	if len(a) != 1 || len(b) != 1 {
		t.Fatalf("deliveries = %d to A and %d to B, want one each", len(a), len(b))
	}
	if got := decodeRequest(t, a[0]); got.SessionID != sessA1 || got.Kind != KindOpen {
		t.Fatalf("A received %+v", got)
	}
	if got := decodeRequest(t, b[0]); got.SessionID != sessB1 || got.Draft[fName] != "for b" {
		t.Fatalf("B received %+v", got)
	}
	// A session that is not known answers with the lookup's own error and
	// delivers nothing.
	if _, err := f.svc.Open(t.Context(), "session-forged", "test.list", ""); err == nil {
		t.Fatal("a session that does not exist opened a screen")
	}
	if len(f.windows.payloads(wsA)) != 1 {
		t.Fatal("a forged session reached a window")
	}
}

func TestUIAE07RateLimitPerSessionAndPerWorkspace(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	open := func(sess string) error {
		_, err := f.svc.Open(t.Context(), sess, "test.list", "")
		return err
	}
	for i := range SessionLimit {
		if err := open(sessA1); err != nil {
			t.Fatalf("request %d: %v", i+1, err)
		}
	}
	err := open(sessA1)
	wantCode(t, err, CodeRateLimited, "")
	var refused *Error
	if !errors.As(err, &refused) || refused.RetryAfter != RateWindow {
		t.Fatalf("retry after = %v, want %v", refused.RetryAfter, RateWindow)
	}
	// Another session of the workspace is not limited by this one.
	if err := open(sessA2); err != nil {
		t.Fatal(err)
	}
	// The workspace cap: 20 per minute across sessions.
	for range SessionLimit - 1 {
		if err := open(sessA2); err != nil {
			t.Fatal(err)
		}
	}
	wantCode(t, open(sessA3), CodeRateLimited, "")
	// Workspace B is not limited by workspace A.
	if err := open(sessB1); err != nil {
		t.Fatal(err)
	}
	// A refused request does not extend the window: it ends 60 s after the first.
	f.clk.Advance(RateWindow - time.Second)
	wantCode(t, open(sessA1), CodeRateLimited, "")
	f.clk.Advance(time.Second)
	if err := open(sessA1); err != nil {
		t.Fatalf("a new window: %v", err)
	}
	if err := open(sessA3); err != nil {
		t.Fatalf("a new window for the workspace: %v", err)
	}
}

func TestUIAE07SlidingWindowAndInvalidCallsCount(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	// Invalid calls count: ten made-up screens use the whole allowance.
	for range SessionLimit {
		_, err := f.svc.Open(t.Context(), sessA1, "no.such", "")
		wantCode(t, err, CodeUnknownScreen, "")
	}
	_, limited := f.svc.Open(t.Context(), sessA1, "test.list", "")
	wantCode(t, limited, CodeRateLimited, "")
	// Malformed arguments count too.
	f.clk.Advance(RateWindow)
	for range SessionLimit {
		wantCode(t, f.svc.Malformed(t.Context(), sessA1, KindPrefill), CodeInvalidValue, "")
	}
	wantCode(t, f.svc.Malformed(t.Context(), sessA1, KindOpen), CodeRateLimited, "")
	// The window slides: five calls at t0 and five at t0+30s free five slots
	// at t0+60s, not ten.
	f.clk.Advance(RateWindow)
	for range 5 {
		if _, err := f.svc.Open(t.Context(), sessA1, "test.list", ""); err != nil {
			t.Fatal(err)
		}
	}
	f.clk.Advance(30 * time.Second)
	for range 5 {
		if _, err := f.svc.Open(t.Context(), sessA1, "test.list", ""); err != nil {
			t.Fatal(err)
		}
	}
	f.clk.Advance(30 * time.Second)
	for i := range 5 {
		if _, err := f.svc.Open(t.Context(), sessA1, "test.list", ""); err != nil {
			t.Fatalf("slot %d after the first five aged out: %v", i, err)
		}
	}
	_, limited = f.svc.Open(t.Context(), sessA1, "test.list", "")
	wantCode(t, limited, CodeRateLimited, "")
	// Listing the screens is not counted.
	for range 3 * SessionLimit {
		f.svc.ListScreens()
	}
}

// wantStatus returns a check for the (Result, error) of a service call, so a
// call can be passed straight to it.
func wantStatus(t *testing.T, status Status, what string) func(Result, error) {
	t.Helper()
	return func(res Result, err error) {
		t.Helper()
		if err != nil || res.Status != status {
			t.Fatalf("%s = %+v, %v, want %s", what, res, err, status)
		}
	}
}

func TestUIAE09MuteDeclinesForTenMinutes(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	if err := f.svc.Mute(t.Context(), sessA1, screenForm); err != nil {
		t.Fatal(err)
	}
	wantStatus(t, StatusDeclined, "prefill during the mute")(f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fName: "x"}))
	wantStatus(t, StatusDeclined, "open during the mute")(f.svc.Open(t.Context(), sessA1, screenForm, ""))
	if len(f.windows.payloads(wsA)) != 0 {
		t.Fatal("a muted request was published")
	}
	// Only that session and that screen are muted.
	wantStatus(t, StatusDelivered, "another screen")(f.svc.Open(t.Context(), sessA1, "test.list", ""))
	wantStatus(t, StatusDelivered, "another session")(f.svc.Open(t.Context(), sessA2, screenForm, ""))
	f.clk.Advance(MuteDuration - time.Second)
	wantStatus(t, StatusDeclined, "one second before the end")(f.svc.Open(t.Context(), sessA1, screenForm, ""))
	f.clk.Advance(time.Second)
	wantStatus(t, StatusDelivered, "after ten minutes")(f.svc.Open(t.Context(), sessA1, screenForm, ""))
}

func TestUIAE09MuteIsOnlyForARegisteredScreenOfAKnownSession(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	if err := f.svc.Mute(t.Context(), sessA1, "test.nothing"); err == nil {
		t.Fatal("muted a screen that is not registered")
	}
	if err := f.svc.Mute(t.Context(), "session-forged", screenForm); err == nil {
		t.Fatal("muted a session that does not exist")
	}
	if len(f.svc.state.mutes) != 0 {
		t.Fatalf("%d mutes were kept for nothing", len(f.svc.state.mutes))
	}
}

func TestUIAE11AuditHasFieldNamesOnly(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	const canary = "canary-value-7731"
	draft := Draft{fName: canary + "-name", fHost: canary + ".internal", fKeyPath: "/home/" + canary + "/id", fPort: json.Number("2222")}
	if _, err := f.prefill(t, sessA1, draft); err != nil {
		t.Fatal(err)
	}
	f.clk.Advance(RateWindow)
	if _, err := f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fName: canary, "bogus": canary}); err == nil {
		t.Fatal("an unknown field passed")
	}
	f.clk.Advance(RateWindow)
	_, err := f.svc.Open(t.Context(), sessA1, "test.form-"+canary, "")
	if err == nil || strings.Contains(err.Error(), canary) {
		t.Fatalf("refusal = %v, want one without the screen text", err)
	}
	entries := f.audit.all()
	if len(entries) != 3 {
		t.Fatalf("%d audit entries, want one per request", len(entries))
	}
	assertAuditEntries(t, entries, canary)
}

func assertAuditEntries(t *testing.T, entries []AuditEntry, canary string) {
	t.Helper()
	first := entries[0]
	if first.Result != "delivered" || first.Kind != KindPrefill || first.Screen != screenForm || first.SessionID != sessA1 || first.WorkspaceID != wsA ||
		!slices.Equal(first.Fields, []string{fHost, fKeyPath, fName, fPort}) {
		t.Fatalf("first entry = %+v", first)
	}
	if entries[1].Result != "unknown_field" || entries[2].Result != "unknown_screen" || entries[2].Screen != "" {
		t.Fatalf("refusals = %+v and %+v", entries[1], entries[2])
	}
	text, err := json.Marshal(entries)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(text), canary) {
		t.Fatalf("the audit holds a value: %s", text)
	}
}

func TestUIAE12DeliveryAndNoWindow(t *testing.T) {
	t.Parallel()
	f := newFixture(t)
	f.svc.opts.Sessions = fakeSessions{byID: map[string]SessionInfo{
		sessA1: {WorkspaceID: wsA, Label: "claude\u202e #a1\x00" + strings.Repeat("z", 60)},
	}}
	f.windows.windows[wsA] = 0
	res, err := f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fName: "old"})
	if err != nil || res.Status != StatusNoWindow || res.RequestID != "" {
		t.Fatalf("no window = %+v, %v", res, err)
	}
	// Nothing was kept: a window that appears later gets only newer requests.
	f.windows.windows[wsA] = 2
	res, err = f.svc.Prefill(t.Context(), sessA1, screenForm, Draft{fName: "new"})
	if err != nil || res.Status != StatusDelivered || res.RequestID == "" {
		t.Fatalf("delivered = %+v, %v", res, err)
	}
	sent := f.windows.payloads(wsA)
	if len(sent) != 1 {
		t.Fatalf("%d payloads, want only the second request", len(sent))
	}
	delivered := decodeRequest(t, sent[0])
	assertDeliveredRequest(t, f, &delivered, res.RequestID)
}

func assertDeliveredRequest(t *testing.T, f *fixture, req *Request, requestID string) {
	t.Helper()
	if req.RequestID != requestID || req.Draft[fName] != "new" || req.SessionID != sessA1 || req.Screen != screenForm {
		t.Fatalf("request = %+v", req)
	}
	if !req.ExpiresAt.Equal(f.clk.Now().Add(RequestTTL)) || RequestTTL != 30*time.Second {
		t.Fatalf("expires at %v, want now + 30 s", req.ExpiresAt)
	}
	if len([]rune(req.SessionLabel)) != maxLabelRunes || strings.ContainsAny(req.SessionLabel, "\u202e\x00") || !strings.HasPrefix(req.SessionLabel, "claude #a1z") {
		t.Fatalf("session label = %q, want the host label cleaned and cut at 40 runes", req.SessionLabel)
	}
}

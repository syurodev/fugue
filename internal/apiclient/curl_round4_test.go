package apiclient

import (
	"context"
	"net/http"
	"net/http/httptest"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/supervise"
)

func testParseCurlRound4Cases(t *testing.T) {
	t.Helper()
	testRound4TemplatedAndSchemelessUserinfo(t)
	testRound4NonUserinfoControls(t)
	testRound4SendHistoryAndSavedLoad(t)
	testRound4UsernamePerfFlagsAndURLRedaction(t)
}

func testRound4TemplatedAndSchemelessUserinfo(t *testing.T) {
	t.Helper()
	const r4User = "usr"
	pw := curlTestSecret("r4u")
	for _, tc := range []struct {
		raw      string
		wantURL  string
		wantUser string
	}{
		{"{{proto}}://" + r4User + ":" + pw + "@h/x", "{{proto}}://h/x", r4User},
		{"{{empty}}http://" + r4User + ":" + pw + "@h/x", "{{empty}}http://h/x", r4User},
		{"{{x}}{{y}}://" + r4User + ":" + pw + "@h/x", "{{x}}{{y}}://h/x", r4User},
		{"{{base}}//" + r4User + ":" + pw + "@h/x", "{{base}}//h/x", r4User},
		{r4User + ":" + pw + "@h/x", "https://h/x", r4User},
		{r4User + ":" + pw + "@localhost:8080/x", "https://localhost:8080/x", r4User},
		{"//" + r4User + ":" + pw + "@h", "//h", r4User},
		{"https:/" + r4User + ":" + pw + "@h", "https:/h", r4User},
		{r4User + ":" + pw + "@c", "https://c", r4User},
		{bareSlashSlashAt, "//", ""},
	} {
		assertUserinfoRejectedAndExtracted(t, tc.raw, tc.wantURL, tc.wantUser, pw)
	}
	assertControlTemplateUserinfo(t, r4User, pw)
	// {{A\x01}}/@0 is a path after a template (FUG-387 L2): kept as written.
	if res, err := ParseCurl("curl '{{A\x01}}/@0'"); err != nil {
		t.Fatalf("ParseCurl({{A}}/@0): %v", err)
	} else if ht, _ := httpTargetOf(&res.Request); ht.URL != "{{A}}/@0" || res.Request.Auth != nil {
		t.Fatalf("{{A}}/@0 changed: url=%q auth=%+v", ht.URL, res.Request.Auth)
	}
	if resZero, err := ParseCurl("curl '0.@/@'"); err != nil {
		t.Fatalf("ParseCurl('0.@/@'): %v", err)
	} else if ht, _ := httpTargetOf(&resZero.Request); ht.URL != "https:///@" || resZero.Request.Auth == nil || resZero.Request.Auth.Username != "0." {
		t.Fatalf("unexpected 0.@/@ result: url=%q auth=%+v", ht.URL, resZero.Request.Auth)
	}
}

func testRound4NonUserinfoControls(t *testing.T) {
	t.Helper()
	for _, raw := range []string{
		"{{base}}/users/{{id}}",
		"/v1/x",
		"localhost:8080/x",
		"host:80/a@b",
		"https://h/p@x",
		"https://h?e=a@b",
		"https://h#a@b",
		"{{base}}/a?cb=https://x.example&email=foo@bar.com",
		"https://[::1]:80/@x",
	} {
		if verr := ValidateRequest(&Request{
			Schema: 1, Name: "r4-ctrl", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: raw},
		}); verr != nil {
			t.Fatalf("ValidateRequest(%q) rejected control URL: %v", raw, verr)
		}
		res, err := ParseCurl("curl '" + raw + "'")
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", raw, err)
		}
		if res.Request.Auth != nil {
			t.Fatalf("ParseCurl(%q) unexpectedly set Auth=%+v", raw, res.Request.Auth)
		}
	}
}

func testRound4SendHistoryAndSavedLoad(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	pw := curlTestSecret("r4hist")
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	// Saved-file load rejects templated-scheme userinfo as BrokenFiles.
	files := newMemFiles()
	files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: dev\nvariables:\n  - name: proto\n    value: http\n"
	files.data[".fugue/api/bad.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000099\nname: Bad\nprotocol: http\ntarget:\n  method: GET\n  url: \"{{proto}}://alice:" + pw + "@" + strings.TrimPrefix(srv.URL, "http://") + "/x\"\n"
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	tree, err := svc.ListCollections(t.Context(), "ws-r4", "")
	if err != nil || len(tree.BrokenFiles) != 1 {
		t.Fatalf("expected 1 broken file for templated userinfo, got tree=%+v err=%v", tree, err)
	}

	// Inline Send with {{proto}}://alice:<pw>@host/x must be rejected (and if pre-exchange fails, history must not leak pw).
	err = f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-r4",
		InlineRequest: &Request{
			Schema: 1, Name: "TemplatedUInfo", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "{{proto}}://alice:" + pw + "@" + strings.TrimPrefix(srv.URL, "http://") + "/x"},
		},
	}, func(ExchangeEvent) error { return nil })
	if errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("inline Send code = %v, want contains_secret", errcode.CodeOf(err))
	}
	listing, lerr := f.svc.ListHistory(t.Context(), "ws-r4", 10, 0)
	if lerr != nil {
		t.Fatalf("ListHistory: %v", lerr)
	}
	for i := range listing.Entries {
		s := &listing.Entries[i]
		if strings.Contains(s.DisplayURL, pw) {
			t.Fatalf("history summary leaked pw: %q", s.DisplayURL)
		}
		if entry, gerr := f.svc.GetHistoryEntry(t.Context(), "ws-r4", s.HistoryID); gerr == nil {
			if ht, _ := httpTargetOf(&entry.Request); strings.Contains(ht.URL, pw) {
				t.Fatalf("history body leaked pw: %q", ht.URL)
			}
		}
	}
}

func testRound4UsernamePerfFlagsAndURLRedaction(t *testing.T) {
	t.Helper()
	testRound4UsernameAndPerf(t)
	testRound4FlagsAndURLRedaction(t)
}

func testRound4UsernameAndPerf(t *testing.T) {
	t.Helper()
	// NF-8: reject ':' and control chars in Auth.Username; ParseCurl keeps raw %3A / %0A.
	for _, badUser := range []string{"a:b", "a\nb", "a\x00b"} {
		if verr := ValidateRequest(&Request{
			Schema: 1, Name: "u", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: r3BaseURL},
			Auth:   &Auth{Type: AuthBasic, Username: badUser},
		}); errcode.CodeOf(verr) != errcode.APIClientInvalid {
			t.Fatalf("ValidateRequest(username=%q) code = %v, want invalid", badUser, errcode.CodeOf(verr))
		}
	}
	if resPct, err := ParseCurl("curl https://alice%3Abob:pw@x.example/"); err != nil || resPct.Request.Auth.Username != "alice%3Abob" {
		t.Fatalf("expected raw %%3A preserved in username, got (%+v, %v)", resPct.Request.Auth, err)
	}

	// NF-3: 64 KiB of repeated unknown flags must parse. Linear growth is
	// asserted by TestAPIE14ParseCurlLinearGrowth; the 10 s context here is
	// only a hang guard.
	largeCmd := "curl " + strings.Repeat("--zz x ", 8500) + r3BaseURL
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	done := make(chan error, 1)
	_ = supervise.Go(ctx, "parse-curl-64k", func(context.Context) error {
		_, perr := ParseCurl(largeCmd)
		done <- perr
		return nil
	})
	select {
	case perr := <-done:
		if perr != nil {
			t.Fatalf("ParseCurl 64 KiB unknown flags: %v", perr)
		}
	case <-ctx.Done():
		t.Fatal("ParseCurl 64 KiB unknown flags exceeded 10s hang guard")
	}
}

func testRound4FlagsAndURLRedaction(t *testing.T) {
	t.Helper()
	// NF-4: --request-target, -Y, -x skipped cleanly.
	resFlags, err := ParseCurl("curl --request-target http://evil:pw@x.example/ -Y 100 -x http://pu:pp@proxy:8080 https://good.example/")
	if err != nil {
		t.Fatalf("ParseCurl NF-4 flags: %v", err)
	}
	if ht, _ := httpTargetOf(&resFlags.Request); ht.URL != "https://good.example/" || resFlags.Request.Auth != nil {
		t.Fatalf("NF-4 leaked target/proxy URL: url=%q auth=%+v", ht.URL, resFlags.Request.Auth)
	}

	// NF-9: 4+ byte password matching URL scheme or path does not corrupt URL.
	for _, tc := range []struct {
		cmd     string
		wantURL string
	}{
		{"curl -u u:http https://x.example/", "https://x.example/"},
		{"curl -u u:test https://x.example/test", "https://x.example/test"},
	} {
		resNF9, errNF9 := ParseCurl(tc.cmd)
		if errNF9 != nil {
			t.Fatalf("ParseCurl(%q): %v", tc.cmd, errNF9)
		}
		if verr := ValidateRequest(&resNF9.Request); verr != nil {
			t.Fatalf("ValidateRequest(%q): %v", tc.cmd, verr)
		}
		if ht, _ := httpTargetOf(&resNF9.Request); ht.URL != tc.wantURL {
			t.Fatalf("ParseCurl(%q) URL = %q, want %q", tc.cmd, ht.URL, tc.wantURL)
		}
	}
}

// TestAPIE14ParseCurlLinearGrowth (NF-3) fails when ParseCurl cost grows
// faster than linearly in input size. It counts heap allocations and bytes,
// not time, so it is stable under -race and coverage. Other parallel tests only
// add noise, so each size takes the minimum of several runs. Linear growth
// gives about 16x for 16x input, quadratic about 256x; the limit is 64x for
// both counters (a per-token re-join grows bytes, not allocation counts).
func TestAPIE14ParseCurlLinearGrowth(t *testing.T) {
	t.Parallel()
	measure := func(n int) (mallocs, bytes uint64) {
		cmd := "curl " + strings.Repeat("--zz x ", n) + r3BaseURL
		mallocs, bytes = ^uint64(0), ^uint64(0)
		for range 7 {
			var before, after runtime.MemStats
			runtime.ReadMemStats(&before)
			if _, err := ParseCurl(cmd); err != nil {
				t.Fatalf("ParseCurl(%d flags): %v", n, err)
			}
			runtime.ReadMemStats(&after)
			mallocs = min(mallocs, after.Mallocs-before.Mallocs)
			bytes = min(bytes, after.TotalAlloc-before.TotalAlloc)
		}
		return mallocs, max(bytes, 1)
	}
	sm, sb := measure(530)
	lm, lb := measure(8500)
	if ratio := float64(lm) / float64(max(sm, 1)); ratio > 64 {
		t.Fatalf("ParseCurl allocations grew %.0fx for 16x input (small=%d large=%d), want <= 64x", ratio, sm, lm)
	}
	if ratio := float64(lb) / float64(sb); ratio > 64 {
		t.Fatalf("ParseCurl allocated bytes grew %.0fx for 16x input (small=%d large=%d), want <= 64x", ratio, sb, lb)
	}
}

// TestAPIE14ParseCurlUnsplittableUserinfo covers forms curl sends as
// credentials but the splitter cannot take apart: three slashes and a
// backslash inside the authority. They must be refused, never saved.
func TestAPIE14ParseCurlUnsplittableUserinfo(t *testing.T) {
	t.Parallel()
	pw := curlTestSecret("unsplit")
	for _, raw := range []string{
		"http:///u:" + pw + "@h/x",
		"https:///u:" + pw + "@h/x",
		"{{proto}}:///u:" + pw + "@h/x",
		"http://u:p\\" + pw + "@h/x",
		"http://h:1\\u:" + pw + "@x/",
		"u:p\\" + pw + "@h/x",
		"http:\\\\\\u:" + pw + "@h",
		"{{A}}\\:u" + pw + "@HTTP://h/x",
		"{{t}}/u:" + pw + "@h", // FUG-399: t may be "https:"
		"{{t}}\\u:" + pw + "@h",
	} {
		_, err := ParseCurl("curl '" + raw + "'")
		if errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("ParseCurl(%q) code = %v, want invalid", raw, errcode.CodeOf(err))
		}
		verr := ValidateRequest(&Request{
			Schema: 1, Name: "u", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: raw},
		})
		if verr == nil {
			t.Fatalf("ValidateRequest(%q) accepted a URL with userinfo", raw)
		}
	}
	for _, raw := range []string{
		"{{base}}/@me", "{{base}}/a@b", "https://{{host}}/@me", "https://{{host}}/a@b",
		"http://h/@me", "https://registry.example/@scope/pkg", "https://h/x?e=a@b", "https://h/p#a@b",
	} {
		if res, err := ParseCurl("curl '" + raw + "'"); err != nil {
			t.Fatalf("ParseCurl(%q) refused a URL without userinfo: %v", raw, err)
		} else if ht, _ := httpTargetOf(&res.Request); (ht.URL != raw && !strings.ContainsAny(raw, "?#")) || res.Request.Auth != nil {
			t.Fatalf("ParseCurl(%q) changed the URL to %q or extracted auth %+v", raw, ht.URL, res.Request.Auth)
		}
	}
	res, err := ParseCurl("curl 'https://u:" + pw + "@h/x'")
	if err != nil || res.Request.Auth == nil || res.Request.Auth.Username != "u" {
		t.Fatalf("plain userinfo must still move to Basic auth: %+v, %v", res.Request.Auth, err)
	}
}

func assertControlTemplateUserinfo(t *testing.T, r4User, pw string) {
	t.Helper()
	// FUG-387: a template that hides a control byte is still a template to
	// curl, so the userinfo behind it must be stripped. ValidateRequest
	// rejects the control byte itself, so only the parse result is checked.
	for _, tc := range []struct{ raw, wantURL, wantUser string }{
		{"{{A\x10}}:/@", "{{A}}:/", ""},
		{"{{A\x10}}://" + r4User + ":" + pw + "@h/x", "{{A}}://h/x", r4User},
		{"{{pro\x02to}}://" + r4User + ":" + pw + "@h/x", "{{proto}}://h/x", r4User},
	} {
		res, err := ParseCurl("curl '" + tc.raw + "'")
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", tc.raw, err)
		}
		ht, _ := httpTargetOf(&res.Request)
		if ht.URL != tc.wantURL || strings.Contains(ht.URL, pw) || independentOracleHasUserinfo(ht.URL) {
			t.Fatalf("ParseCurl(%q) URL = %q, want %q", tc.raw, ht.URL, tc.wantURL)
		}
		if res.Request.Auth == nil || res.Request.Auth.Username != tc.wantUser {
			t.Fatalf("ParseCurl(%q) Auth = %+v, want user %q", tc.raw, res.Request.Auth, tc.wantUser)
		}
	}
}

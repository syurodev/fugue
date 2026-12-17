package apiclient

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func testParseCurlRound5Cases(t *testing.T) {
	t.Helper()
	testRound5N1TemplatesAndSend(t)
	testRound5N2BackslashAndControlChars(t)
	testRound5SelfReviewEdgeCases(t)
}

func testRound5N1TemplatesAndSend(t *testing.T) {
	t.Helper()
	const r5User = "u5"
	pw := curlTestSecret("r5n1")
	n1Cases := []struct {
		raw      string
		wantUser string
	}{
		{"{{p}}:{{q}}//" + r5User + ":" + pw + "@127.0.0.1:8080/x", r5User},
		{"http:{{e}}//" + r5User + ":" + pw + "@127.0.0.1:8080/x", r5User},
		{"http:/{{e}}/" + r5User + ":" + pw + "@127.0.0.1:8080/x", r5User},
		{"http:{{sl}}/" + r5User + ":" + pw + "@127.0.0.1:8080/x", r5User},
		{"https://{{alice:" + pw + "@}}host/x", "{{alice"},
	}
	for _, tc := range n1Cases {
		assertN1RejectedAndParsed(t, tc.raw, tc.wantUser, pw)
	}

	// {{a:b}}@h has ':' inside non-template braces, so it is treated literally and extracted.
	resAB, err := ParseCurl("curl 'https://{{a:b}}@h/x'")
	if err != nil {
		t.Fatalf("ParseCurl {{a:b}}@h: %v", err)
	}
	if htAB, _ := httpTargetOf(&resAB.Request); htAB.URL != "https://h/x" || resAB.Request.Auth == nil || resAB.Request.Auth.Username != "{{a" {
		t.Fatalf("expected stripped URL https://h/x and username {{a, got url=%q auth=%+v", htAB.URL, resAB.Request.Auth)
	}

	// Send with {{alice:PW@}} must fail with missing_variable without echoing PW.
	f := newHistoryFixture(t)
	err = f.svc.Send(t.Context(), &SendInput{
		WorkspaceID: "ws-r5",
		InlineRequest: &Request{
			Schema: 1, Name: "BadVar", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: "https://example.com/{{alice:" + pw + "@}}"},
		},
	}, func(ExchangeEvent) error { return nil })
	if err == nil || strings.Contains(err.Error(), pw) {
		t.Fatalf("expected error without password %q, got %v", pw, err)
	}

	// https://{{host}}/@alice must remain accepted.
	if verr := ValidateRequest(&Request{
		Schema: 1, Name: "ok-at", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "https://{{host}}/@alice"},
	}); verr != nil {
		t.Fatalf("ValidateRequest(https://{{host}}/@alice) rejected: %v", verr)
	}

	assertN1SavedAndSendRejected(t, f, pw)
}

func assertN1RejectedAndParsed(t *testing.T, rawURL, wantUser, pw string) {
	t.Helper()
	verr := ValidateRequest(&Request{
		Schema: 1, Name: "n1", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: rawURL},
	})
	if errcode.CodeOf(verr) != errcode.APIClientContainsSecret {
		t.Fatalf("ValidateRequest(%q) = %v, want contains_secret", rawURL, verr)
	}
	for _, cmd := range []string{"curl '" + rawURL + "'", "curl --url '" + rawURL + "'"} {
		res, err := ParseCurl(cmd)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", cmd, err)
		}
		ht, _ := httpTargetOf(&res.Request)
		if strings.Contains(ht.URL, pw) {
			t.Fatalf("ParseCurl(%q) leaked password in URL %q", cmd, ht.URL)
		}
		if res.Request.Auth == nil || res.Request.Auth.Username != wantUser {
			t.Fatalf("ParseCurl(%q) Auth=%+v, want user %q", cmd, res.Request.Auth, wantUser)
		}
	}
}

func assertN1SavedAndSendRejected(t *testing.T, f *historyFixture, pw string) {
	t.Helper()
	var gotAuth string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotAuth = r.Header.Get("Authorization")
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()
	hostPort := strings.TrimPrefix(srv.URL, "http://")

	files := newMemFiles()
	files.data[".fugue/api/environments/dev.yaml"] = "schema: 1\nname: dev\nenv_label: dev\nvariables:\n  - name: p\n    value: http\n  - name: q\n    value: \"\"\n  - name: e\n    value: \"\"\n  - name: sl\n    value: \"/\"\n"
	files.data[".fugue/api/n1.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000101\nname: N1\nprotocol: http\ntarget:\n  method: GET\n  url: \"{{p}}:{{q}}//usr:" + pw + "@" + hostPort + "/x\"\n"
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	tree, err := svc.ListCollections(t.Context(), "ws-r5", "")
	if err != nil || len(tree.BrokenFiles) != 1 {
		t.Fatalf("expected 1 broken file for N1 request, got %+v (%v)", tree, err)
	}

	f.files.data[".fugue/api/environments/dev.yaml"] = files.data[".fugue/api/environments/dev.yaml"]
	for _, u := range []string{
		"{{p}}:{{q}}//usr:" + pw + "@" + hostPort + "/x",
		"http:{{e}}//usr:" + pw + "@" + hostPort + "/x",
		"http:/{{e}}/usr:" + pw + "@" + hostPort + "/x",
		"http:{{sl}}/usr:" + pw + "@" + hostPort + "/x",
	} {
		serr := f.svc.Send(t.Context(), &SendInput{
			WorkspaceID: "ws-r5", EnvironmentName: testEnvDev,
			InlineRequest: &Request{
				Schema: 1, Name: "N1Inline", Protocol: ProtocolHTTP,
				Target: &HTTPTarget{Method: http.MethodGet, URL: u},
			},
		}, func(ExchangeEvent) error { return nil })
		if errcode.CodeOf(serr) != errcode.APIClientContainsSecret || gotAuth != "" {
			t.Fatalf("Send(%q) code=%v auth=%q, want contains_secret and no request", u, errcode.CodeOf(serr), gotAuth)
		}
	}
}

func testRound5N2BackslashAndControlChars(t *testing.T) {
	t.Helper()
	f := newHistoryFixture(t)
	pw := curlTestSecret("r5n2")
	n2Cases := []struct {
		raw      string
		wantCode errcode.Code
	}{
		{`\\u5:` + pw + `@127.0.0.1:8080/x`, errcode.APIClientContainsSecret},
		{"\u200bhttp://u5:" + pw + "@127.0.0.1:8080/x", errcode.APIClientInvalid},
		{"1http://u5:" + pw + "@127.0.0.1:8080/x", ""},
	}
	for i, tc := range n2Cases {
		verr := ValidateRequest(&Request{
			Schema: 1, Name: "n2", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: tc.raw},
		})
		if errcode.CodeOf(verr) != tc.wantCode {
			t.Fatalf("ValidateRequest(%q) = %v, want %v", tc.raw, verr, tc.wantCode)
		}
		if res, perr := ParseCurl("curl '" + tc.raw + "'"); perr == nil {
			if ht, _ := httpTargetOf(&res.Request); strings.Contains(ht.URL, pw) {
				t.Fatalf("ParseCurl(%q) leaked pw in URL %q", tc.raw, ht.URL)
			}
		}
		assertN2HistoryRedacted(t, f, "ws-n2", "N2Row"+string(rune('A'+i)), tc.raw, pw, tc.wantCode)
	}
}

func assertN2HistoryRedacted(t *testing.T, f *historyFixture, ws, name, rawURL, pw string, code errcode.Code) {
	t.Helper()
	plan := &sendPlan{
		req:     Request{Schema: 1, Name: name, Protocol: ProtocolHTTP, Target: &HTTPTarget{Method: http.MethodGet, URL: rawURL}},
		ht:      HTTPTarget{Method: http.MethodGet, URL: rawURL},
		display: DisplayView{Method: http.MethodGet, URL: rawURL},
	}
	f.svc.recordPreExchangeError(t.Context(), &SendInput{WorkspaceID: ws}, plan, errcode.New(code, "bad "+pw))
	sum, ok := findHistorySummaryByName(t, f, ws, name)
	if !ok || sum.DisplayURL != "[invalid URL]" || strings.Contains(sum.DisplayURL, pw) {
		t.Fatalf("N2 summary for %q = (%v, %q), want [invalid URL]", rawURL, ok, sum.DisplayURL)
	}
	entry, gerr := f.svc.GetHistoryEntry(t.Context(), ws, sum.HistoryID)
	if gerr != nil {
		t.Fatalf("GetHistoryEntry(%s): %v", name, gerr)
	}
	if ht, _ := httpTargetOf(&entry.Request); ht.URL != "[invalid URL]" || strings.Contains(ht.URL, pw) {
		t.Fatalf("N2 body URL for %q = %q, want [invalid URL]", rawURL, ht.URL)
	}
}

func testRound5SelfReviewEdgeCases(t *testing.T) {
	t.Helper()
	for _, tmpl := range []string{"{{base}}/v1/users", "{{proto}}://{{host}}/v1"} {
		if got := sanitizeHistoryURL(NewRedactor(nil), tmpl); got != tmpl {
			t.Fatalf("sanitizeHistoryURL(%q) = %q, want %q", tmpl, got, tmpl)
		}
	}
	pw := curlTestSecret("zwsp")
	if _, _, _, hasUser := extractURLUserinfo("\u200b{{p}}:{{q}}//u:" + pw + "@h"); !hasUser {
		t.Fatal("expected extractURLUserinfo to catch userinfo after leading format char")
	}
}

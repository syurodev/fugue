package apiclient

import (
	"net/http"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	r3BaseURL = "https://x.example/"
	r3TestURL = "https://x.example/test"
)

func testParseCurlRound3Cases(t *testing.T) {
	t.Helper()
	testRound3UserinfoVariants(t)
	testRound3NonUserinfoNestedURLs(t)
	testRound3ShortSecretsNoCorruption(t)
	testRound3SkippedURLFlagsAndUnknownArg(t)
	testRound3URLEncodeAndCookie(t)
	testRound3TemplateURLs(t)
}

func testRound3UserinfoVariants(t *testing.T) {
	t.Helper()
	pw := curlTestSecret("r3u")
	for _, tc := range []struct {
		raw      string
		wantURL  string
		wantUser string
	}{
		{bareSlashSlashAt, "//", ""},
		{"//u:" + pw + "@h", "//h", "u"},
		{"https:/u:" + pw + "@h", "https:/h", "u"},
		{`https:\\u:` + pw + `@h`, `https:\\h`, "u"},
		{"HTTPS://u:" + pw + "@h", "HTTPS://h", "u"},
		{"https://u:" + pw + "@{{host}}/x", "https://{{host}}/x", "u"},
		{"https://alice%40corp:" + pw + "@x.example/", r3BaseURL, "alice@corp"},
	} {
		assertUserinfoRejectedAndExtracted(t, tc.raw, tc.wantURL, tc.wantUser, pw)
	}
}

func assertUserinfoRejectedAndExtracted(t *testing.T, rawURL, wantURL, wantUser, secret string) {
	t.Helper()
	verr := ValidateRequest(&Request{
		Schema: 1, Name: "r3-uinfo", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: rawURL},
	})
	if errcode.CodeOf(verr) != errcode.APIClientContainsSecret {
		t.Fatalf("ValidateRequest(%q) code = %v, want contains_secret", rawURL, errcode.CodeOf(verr))
	}
	res, err := ParseCurl("curl '" + rawURL + "'")
	if err != nil {
		t.Fatalf("ParseCurl(%q): %v", rawURL, err)
	}
	ht, _ := httpTargetOf(&res.Request)
	if ht.URL != wantURL {
		t.Fatalf("ParseCurl(%q) URL = %q, want %q", rawURL, ht.URL, wantURL)
	}
	if res.Request.Auth == nil || res.Request.Auth.Type != AuthBasic || res.Request.Auth.Username != wantUser {
		t.Fatalf("ParseCurl(%q) Auth = %+v, want user %q", rawURL, res.Request.Auth, wantUser)
	}
	if strings.Contains(ht.URL, secret) {
		t.Fatalf("secret leaked in URL %q", ht.URL)
	}
}

func testRound3NonUserinfoNestedURLs(t *testing.T) {
	t.Helper()
	for _, raw := range []string{
		"https://x.example/users/@alice?email=a@b.com",
		"{{base}}/a?cb=https://x.example&email=foo@bar.com",
		"/relative?cb=http://x&e=a@b",
	} {
		if verr := ValidateRequest(&Request{
			Schema: 1, Name: "r3-nonu", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: raw},
		}); verr != nil {
			t.Fatalf("ValidateRequest(%q) rejected non-userinfo URL: %v", raw, verr)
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

func testRound3ShortSecretsNoCorruption(t *testing.T) {
	t.Helper()
	for _, tc := range []struct {
		cmd     string
		secrets []string
		wantURL string
	}{
		{"curl --tlsuser tu --tlspassword tp " + r3BaseURL, []string{"tp"}, r3BaseURL},
		{"curl --proxy-pass e " + r3TestURL, nil, r3TestURL},
		{"curl --oauth2-bearer tok -u ex " + r3TestURL, []string{"tok"}, r3TestURL},
		{"curl https://alice:s@x.example/", nil, r3BaseURL},
		{"curl -u bob:t " + r3TestURL, nil, r3TestURL},
	} {
		res, err := ParseCurl(tc.cmd)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", tc.cmd, err)
		}
		if verr := ValidateRequest(&res.Request); verr != nil {
			t.Fatalf("ValidateRequest(%q) failed: %v (req=%+v)", tc.cmd, verr, res.Request)
		}
		ht, _ := httpTargetOf(&res.Request)
		if ht.URL != tc.wantURL {
			t.Fatalf("ParseCurl(%q) URL = %q, want %q", tc.cmd, ht.URL, tc.wantURL)
		}
		joined := strings.Join(append(append([]string(nil), res.DroppedFlags...), res.Warnings...), "\n")
		for _, s := range tc.secrets {
			if strings.Contains(joined, s) {
				t.Fatalf("secret %q leaked into flags/warnings %q", s, joined)
			}
		}
	}
}

func testRound3SkippedURLFlagsAndUnknownArg(t *testing.T) {
	t.Helper()
	for _, cmd := range []string{
		"curl --preproxy http://pu:pp@proxy:8080 " + r3BaseURL,
		"curl --doh-url https://du:dp@d.example/q " + r3BaseURL,
	} {
		res, err := ParseCurl(cmd)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", cmd, err)
		}
		ht, _ := httpTargetOf(&res.Request)
		if ht.URL != r3BaseURL || res.Request.Auth != nil {
			t.Fatalf("ParseCurl(%q) leaked proxy/doh URL: url=%q auth=%+v", cmd, ht.URL, res.Request.Auth)
		}
	}
	resUnk, err := ParseCurl("curl --made-up-opt someval https://x.example/")
	if err != nil {
		t.Fatalf("ParseCurl unknown arg: %v", err)
	}
	if !strings.Contains(strings.Join(resUnk.Warnings, "\n"), "dropped unknown flag argument after --made-up-opt") {
		t.Fatalf("expected unknown arg warning, got %v", resUnk.Warnings)
	}
}

func testRound3URLEncodeAndCookie(t *testing.T) {
	t.Helper()
	resKeyless, err := ParseCurl("curl --data-urlencode 'hello world' --data-urlencode '=a b' https://x.example/k")
	if err != nil {
		t.Fatalf("keyless urlencode: %v", err)
	}
	htK, _ := httpTargetOf(&resKeyless.Request)
	if htK.Body == nil || htK.Body.Kind != BodyText || htK.Body.Text != "hello+world&a+b" {
		t.Fatalf("keyless urlencode body = %+v", htK.Body)
	}

	resMix, err := ParseCurl("curl -d a=b --data-urlencode 'c=d e' https://x.example/m")
	if err != nil {
		t.Fatalf("mixed -d and --data-urlencode: %v", err)
	}
	htM, _ := httpTargetOf(&resMix.Request)
	wantForm := []KeyValue{{Key: "a", Value: "b"}, {Key: "c", Value: "d e"}}
	if htM.Body == nil || htM.Body.Kind != BodyFormURLEncoded || cmp.Diff(wantForm, htM.Body.Form) != "" {
		t.Fatalf("mixed form = %+v, want %+v", htM.Body, wantForm)
	}

	resCookie, err := ParseCurl("curl -b cookies.txt https://x.example/c")
	if err != nil {
		t.Fatalf("cookie file: %v", err)
	}
	htC, _ := httpTargetOf(&resCookie.Request)
	if len(htC.Headers) != 0 || !strings.Contains(strings.Join(resCookie.Warnings, "\n"), "cookie file not read") {
		t.Fatalf("expected cookie file warning and no Cookie header: headers=%+v warnings=%v", htC.Headers, resCookie.Warnings)
	}
}

func testRound3TemplateURLs(t *testing.T) {
	t.Helper()
	for _, tmplURL := range []string{"{{base}}/a", "/{{p}}", "https://x.example/{{p}}"} {
		resT, errT := ParseCurl("curl '" + tmplURL + "'")
		if errT != nil {
			t.Fatalf("ParseCurl(%q): %v", tmplURL, errT)
		}
		htT, _ := httpTargetOf(&resT.Request)
		if htT.URL != tmplURL {
			t.Fatalf("template URL %q escaped to %q", tmplURL, htT.URL)
		}
	}
}

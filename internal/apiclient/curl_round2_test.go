package apiclient

import (
	"net/http"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func testParseCurlRound2Cases(t *testing.T) {
	t.Helper()
	testRound2UserinfoExtraction(t)
	testRound2UserinfoTemplatesAndAt(t)
	testRound2NewLongFlags(t)
	testRound2ShortFlagStop(t)
	testRound2URLEncode(t)
	testRound2Sanitization(t)
}

func testRound2UserinfoExtraction(t *testing.T) {
	t.Helper()
	pw := curlTestSecret("uinfo")
	for _, raw := range []string{
		"curl https://alice:" + pw + "@{{host}}/x",
		"curl https://alice:" + pw + "%zz@x.example/",
		"curl ' https://alice:" + pw + "@x.example/'",
		"curl --url https://alice:" + pw + "@{{host}}/y",
	} {
		res, err := ParseCurl(raw)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", raw, err)
		}
		if res.Request.Auth == nil || res.Request.Auth.Type != AuthBasic || len(res.PendingSecrets) == 0 {
			t.Fatalf("expected Basic auth + pending secret for %q, got %+v", raw, res)
		}
		ht, _ := httpTargetOf(&res.Request)
		if strings.Contains(ht.URL, pw) || strings.Contains(ht.URL, "@") {
			t.Fatalf("userinfo leaked into URL %q", ht.URL)
		}
		u := strings.TrimSpace(strings.TrimPrefix(raw, "curl "))
		u = strings.TrimPrefix(u, "--url ")
		u = strings.Trim(u, "'")
		verr := ValidateRequest(&Request{
			Schema: 1, Name: "bad-uinfo", Protocol: ProtocolHTTP,
			Target: &HTTPTarget{Method: http.MethodGet, URL: u},
		})
		if errcode.CodeOf(verr) != errcode.APIClientContainsSecret {
			t.Fatalf("ValidateRequest should reject userinfo in %q, got %v", raw, verr)
		}
	}
}

func testRound2UserinfoTemplatesAndAt(t *testing.T) {
	t.Helper()
	// N1: templated user/pass in ParseCurl keeps {{ref}} without creating redundant pending secret,
	// while ValidateRequest still rejects userinfo in URL.
	resTpl, err := ParseCurl("curl https://{{user}}:{{pass}}@x.example/x")
	if err != nil || resTpl.Request.Auth == nil || resTpl.Request.Auth.Username != "{{user}}" || resTpl.Request.Auth.Password != "{{pass}}" {
		t.Fatalf("templated userinfo ParseCurl = (%+v, %v)", resTpl, err)
	}
	if verr := ValidateRequest(&Request{
		Schema: 1, Name: "tpl", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "https://{{user}}:{{pass}}@x.example/x"},
	}); errcode.CodeOf(verr) != errcode.APIClientContainsSecret {
		t.Fatalf("ValidateRequest should reject templated userinfo, got %v", verr)
	}

	// N1: @ in path or query is NOT userinfo.
	atURL := "https://x.example/users/@alice?email=a@b.com"
	resAt, err := ParseCurl("curl " + atURL)
	if err != nil || resAt.Request.Auth != nil {
		t.Fatalf("@ in path/query treated as userinfo: (%+v, %v)", resAt, err)
	}
	if verr := ValidateRequest(&Request{
		Schema: 1, Name: "at", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: atURL},
	}); verr != nil {
		t.Fatalf("ValidateRequest rejected valid @ in path/query: %v", verr)
	}
}

func testRound2NewLongFlags(t *testing.T) {
	t.Helper()
	pw := curlTestSecret("jsonpw")
	tok := curlTestSecret("oauth2")
	qkey := curlTestSecret("uquery")

	resJSON, err := ParseCurl(`curl --json '{"password":"` + pw + `"}' https://x.example/j`)
	if err != nil || len(resJSON.PendingSecrets) == 0 {
		t.Fatalf("--json ParseCurl = (%+v, %v)", resJSON, err)
	}
	htJSON, _ := httpTargetOf(&resJSON.Request)
	if htJSON.Body == nil || htJSON.Body.Kind != BodyJSON || strings.Contains(htJSON.Body.Text, pw) {
		t.Fatalf("--json body = %+v", htJSON.Body)
	}

	resOA, err := ParseCurl(`curl --oauth2-bearer ` + tok + ` --url-query api_key=` + qkey + ` host.only/a https://x.example/oa`)
	if err != nil || resOA.Request.Auth == nil || resOA.Request.Auth.Type != AuthBearer || len(resOA.PendingSecrets) < 2 {
		t.Fatalf("--oauth2-bearer ParseCurl = (%+v, %v)", resOA, err)
	}
	htOA, _ := httpTargetOf(&resOA.Request)
	if htOA.URL != "https://x.example/oa" {
		t.Fatalf("expected scheme URL preference, got %q", htOA.URL)
	}
}

func testRound2ShortFlagStop(t *testing.T) {
	t.Helper()
	resShort, err := ParseCurl(`curl -Zpa55word -Zabc https://x.example/s`)
	if err != nil {
		t.Fatalf("short stop ParseCurl: %v", err)
	}
	if diff := cmp.Diff([]string{"-Z", "-Z"}, resShort.DroppedFlags); diff != "" {
		t.Fatalf("DroppedFlags mismatch (-want +got):\n%s", diff)
	}
	htShort, _ := httpTargetOf(&resShort.Request)
	if len(htShort.Headers) != 0 {
		t.Fatalf("expected no Cookie header from -Yabc, got %+v", htShort.Headers)
	}
}

func testRound2URLEncode(t *testing.T) {
	t.Helper()
	pw := curlTestSecret("uenc")
	resEnc, err := ParseCurl(`curl --data-urlencode 'password=` + pw + `&efgh=tail%+ ' --data-urlencode 'f@local.txt' https://x.example/e`)
	if err != nil {
		t.Fatalf("--data-urlencode ParseCurl: %v", err)
	}
	htEnc, _ := httpTargetOf(&resEnc.Request)
	if htEnc.Body == nil || len(htEnc.Body.Form) != 1 || htEnc.Body.Form[0].Key != "password" || len(resEnc.PendingSecrets) != 1 {
		t.Fatalf("unexpected --data-urlencode result: %+v", resEnc)
	}
	if strings.Contains(htEnc.Body.Form[0].Value, pw) {
		t.Fatalf("secret leaked into form value: %+v", htEnc.Body.Form[0])
	}
	if !strings.Contains(strings.Join(resEnc.Warnings, "\n"), "@local.txt") {
		t.Fatalf("expected @local.txt warning, got %v", resEnc.Warnings)
	}
}

func testRound2Sanitization(t *testing.T) {
	t.Helper()
	if verr := ValidateRequest(&Request{
		Schema: 1, Name: "m", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: "GET\r\nX: y", URL: "https://x.example"},
	}); errcode.CodeOf(verr) != errcode.APIClientInvalid {
		t.Fatalf("ValidateRequest CR/LF method code = %v, want invalid", errcode.CodeOf(verr))
	}
	resSan, err := ParseCurl(`curl -k --insecure -H @hdr.txt $'https://x.example/\xff?q=a%0d%0ab'`)
	if err != nil {
		t.Fatalf("sanitization ParseCurl: %v", err)
	}
	htSan, _ := httpTargetOf(&resSan.Request)
	if len(htSan.Query) != 1 || htSan.Query[0].Value != "ab" {
		t.Fatalf("expected stripped query value 'ab', got %+v", htSan.Query)
	}
	if resSan.Request.Name == "" {
		t.Fatal("expected sanitized non-empty request name")
	}
	if len(resSan.Warnings) != 3 {
		t.Fatalf("expected 3 deduped warnings (-k, @hdr.txt, query strip), got %v", resSan.Warnings)
	}
}

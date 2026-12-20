package apiclient

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestFuzzOracle_FUG399_SkipOnlyTornTemplatePasswords: a password with braces
// is skipped only when it is a piece of a template present in the URL.
func TestFuzzOracle_FUG399_SkipOnlyTornTemplatePasswords(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		pass, url string
		skip      bool
	}{
		{"{{A}", "{{A}}:{{A}@h", true},
		{"{{A}}x{{A}}", "u:{{A}}x{{A}}@h", true},
		{"p{x}wQQ", "u:p{x}wQQ@h", false},
		{"{{Abc", "u:{{Abc@h", false},
		{"{a b}", "u:{a b}@h", false},
		{"{{A}}", "u:{{A}}@h", true},
		{"abc", "u:abc@h", true},
		{"abcd", "u:abcd@h", false},
	} {
		if got := skipFuzzPassword(tc.pass, tc.url); got != tc.skip {
			t.Errorf("skipFuzzPassword(%q, %q) = %v, want %v", tc.pass, tc.url, got, tc.skip)
		}
	}
}

// TestParseCurl_FUG399_LeadingTemplateSingleSlashCredential: with t="https:"
// the URL "{{t}}/u:PW@h" is "https:/u:PW@h" to curl, so it is refused.
func TestParseCurl_FUG399_LeadingTemplateSingleSlashCredential(t *testing.T) {
	t.Parallel()
	pw := curlTestSecret("fug399")
	for _, raw := range []string{"{{t}}/u:" + pw + "@h", "{{t}}/u:" + pw + "@h/x?q=1", "{{t}}/0\\:@", "http{{s}}/u:" + pw + "@h", "x{{t}}/u:" + pw + "@h"} {
		if _, err := ParseCurl("curl '" + raw + "'"); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("ParseCurl(%q) code = %v, want invalid", raw, errcode.CodeOf(err))
		}
		if !independentOracleHasUserinfo(raw) {
			t.Fatalf("oracle must see userinfo in %q", raw)
		}
	}
	for _, raw := range []string{"{{base}}/@me", "{{base}}/a@b", "{{base}}/x/a:b@c", "{{t}}/{{u}}@h"} {
		res, err := ParseCurl("curl '" + raw + "'")
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", raw, err)
		}
		if ht, _ := httpTargetOf(&res.Request); ht.URL != raw || res.Request.Auth != nil {
			t.Fatalf("ParseCurl(%q) changed URL to %q or set auth", raw, ht.URL)
		}
		assertFuzzCurlInvariants(t, "curl '"+raw+"'", &res)
	}
}

// TestParseCurl_FUG399_URLSecretNotInName: "secret://00" is redacted to
// "secret:{{url_secret}}"; the Name must not keep the host fragment "00" of the
// redacted text.
func TestParseCurl_FUG399_URLSecretNotInName(t *testing.T) {
	t.Parallel()
	const raw = "secret://00"
	res, err := ParseCurl(raw)
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	ht, _ := httpTargetOf(&res.Request)
	if res.Request.Name != "GET request" || ht.URL != "secret:{{url_secret}}" {
		t.Fatalf("Name %q URL %q, want %q %q", res.Request.Name, ht.URL, "GET request", "secret:{{url_secret}}")
	}
	assertFuzzCurlInvariants(t, raw, &res)
}

// TestParseCurl_FUG399_NameFromEscapedPath: the Name never shows more than the
// URL: a percent-encoded path stays encoded, so a redacted key cannot reappear
// decoded in the Name.
func TestParseCurl_FUG399_NameFromEscapedPath(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{
		"https://h/AKIAIOSFODNN7EXAMPLE/%41KIAIOSFODNN7EXAMPLE",
		"https://h/%41KIAIOSFODNN7EXAMPLE/x",
	} {
		res, err := ParseCurl("curl " + raw)
		if err != nil {
			t.Fatalf("ParseCurl(%q): %v", raw, err)
		}
		if strings.Contains(res.Request.Name, "AKIAIOSFODNN7EXAMPLE") {
			t.Fatalf("Name %q shows the decoded key for %q", res.Request.Name, raw)
		}
		assertFuzzCurlInvariants(t, "curl "+raw, &res)
	}
}

// TestParseCurl_FUG399_InvalidUTF8ShortFlag: an invalid UTF-8 byte in a short
// flag cluster must not panic the importer.
func TestParseCurl_FUG399_InvalidUTF8ShortFlag(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{"$'-\\x80'", "curl -s\x80X https://h", "curl -\xff https://h"} {
		res, err := ParseCurl(raw)
		if err != nil {
			t.Logf("ParseCurl(%q): %v", raw, err) // an error is fine; a panic is not
			continue
		}
		assertFuzzCurlInvariants(t, raw, &res)
	}
}

func assertNoPassInAuthUsername(t *testing.T, req *Request, st *curlState, user, pass string) {
	t.Helper()
	if req.Auth == nil {
		return
	}
	if st.hasBasicUser && st.oauth2Bearer == "" {
		// With -u the Username is the flag's user, never the URL userinfo. It
		// may equal the password by coincidence ("-u0000 ':0000@'"), so the
		// check is exact instead of by containment (FUG-399).
		if want, _, _ := strings.Cut(st.basicUser, ":"); req.Auth.Username != want {
			t.Fatalf("Auth.Username %q, want the -u user %q", req.Auth.Username, want)
		}
		return
	}
	// The oracle reads the userinfo from the trimmed URL, the importer keeps the
	// user's own surrounding spaces ("'  !  : !  @'"): that is the same user.
	if strings.TrimSpace(req.Auth.Username) == strings.TrimSpace(user) {
		return
	}
	if passLeaksIntoUsername(req.Auth.Username, user, pass) {
		t.Fatalf("userinfo password %q leaked into Auth.Username %q", pass, req.Auth.Username)
	}
}

// passLeaksIntoUsername: a brace password can be a torn piece of a template in
// the user text ("}{{y" in "}{{y}}"), so it is compared against the Username
// without valid templates. A password without braces is checked against the
// whole Username, so a template NAME holding it ("x{{hunter22}}") is a leak.
func passLeaksIntoUsername(username, user, pass string) bool {
	if strings.ContainsAny(pass, "{}") {
		username = varRefValidRe.ReplaceAllString(username, "")
	}
	return !strings.Contains(user, pass) && strings.Contains(username, pass)
}

// TestFuzzOracle_FUG399_TemplateOnlyUserinfoSkipIsNarrow: the skip covers only
// leading templates plus backslashes before "@"; everything else is flagged.
func TestFuzzOracle_FUG399_TemplateOnlyUserinfoSkipIsNarrow(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{"{{A}}\\\\\\@0", "{{A}}{{A}}\\\\\\@", "{\x03{A}}\\\\\\@"} {
		if independentOracleHasUserinfo(raw) {
			t.Errorf("oracle flags template-only userinfo %q", raw)
		}
	}
	for _, raw := range []string{
		`{{A}}\\\u:PW@h`, `{{A}}\\\\\\u@0`, `{{A}}\\\\\\x{{B}}@0`, `{{A}}a\\\\@0`,
		`{{A}}\\\\\\:@h`, `{{A}}\\\\\\@@h`, `{{A}}\\\\\\{{B}}:PW@h`,
		`AKIAIOSFODNN7EXAMPLE{{A}}\\\@h`,
	} {
		if !independentOracleHasUserinfo(raw) {
			t.Errorf("oracle must flag %q", raw)
		}
	}
}

// TestParseCurl_FUG399_TemplateBeforeSlashesNeverKeepsPassword: a template in
// or after a scheme-like prefix, then slashes, is an authority to curl when
// the template resolves to ":" or "https:". The password must not stay in the
// saved URL: the import either refuses or moves it into Auth.
func TestParseCurl_FUG399_TemplateBeforeSlashesNeverKeepsPassword(t *testing.T) {
	t.Parallel()
	const pw = "PWXYZ"
	for _, raw := range []string{
		"http{{s}}//u:" + pw + "@h", "http{{s}}///u:" + pw + "@h", `x{{A}}\/` + pw + ":u@h",
		"ht{{a}}ps{{b}}//u:" + pw + "@h", "/{{B}}u:" + pw + `\@h`, "{{t}}//u:" + pw + "@h",
	} {
		cmd := "curl '" + raw + "'"
		res, err := ParseCurl(cmd)
		if err != nil {
			continue
		}
		if ht, _ := httpTargetOf(&res.Request); strings.Contains(ht.URL, pw) {
			t.Fatalf("ParseCurl(%q) kept the password in URL %q", raw, ht.URL)
		}
		assertFuzzCurlInvariants(t, cmd, &res)
	}
}

// TestParseCurl_FUG399_NameFromRawPathIPv6Zone: a zone host "[fe80::1%25en0]"
// must not push the path through the decoded fallback.
func TestParseCurl_FUG399_NameFromRawPathIPv6Zone(t *testing.T) {
	t.Parallel()
	raw := "curl 'https://[fe80::1%25en0]/{{x}}/%41KIAIOSFODNN7EXAMPLE'"
	res, err := ParseCurl(raw)
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	if strings.Contains(res.Request.Name, "AKIAIOSFODNN7EXAMPLE") {
		t.Fatalf("Name %q shows the decoded key", res.Request.Name)
	}
	assertFuzzCurlInvariants(t, raw, &res)
}

// TestParseCurl_FUG399_LongLiteralBeforeTemplateBackslashes records what the
// product does with a key-like literal before a template and backslashes.
func TestParseCurl_FUG399_LongLiteralBeforeTemplateBackslashes(t *testing.T) {
	t.Parallel()
	raw := `curl 'AKIAIOSFODNN7EXAMPLE{{A}}\\\\\\@h'` // #nosec G101 -- the AWS documentation example key
	res, err := ParseCurl(raw)
	if err != nil {
		t.Logf("refused: %v", err)
		return
	}
	ht, _ := httpTargetOf(&res.Request)
	t.Logf("kept URL %q name %q auth %+v", ht.URL, res.Request.Name, res.Request.Auth)
	if strings.Contains(ht.URL, "AKIAIOSFODNN7EXAMPLE") {
		t.Fatalf("key kept in URL %q", ht.URL)
	}
}

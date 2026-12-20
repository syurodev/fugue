package apiclient

import (
	"encoding/base64"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"testing"
	"unicode"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const bareSlashSlashAt = "//@"

func curlTestSecret(tag string) string {
	return "val-" + tag + "-" + strings.Repeat("x", 12)
}

func TestAPIE14ParseCurlTableAndSecurity(t *testing.T) {
	t.Parallel()
	for _, sub := range []struct {
		name string
		fn   func(*testing.T)
	}{
		{"table_and_metacharacters", testParseCurlTableAndMetachars},
		{"planted_secret_sentinel_extracted_everywhere", testParseCurlPlantedSecrets},
		{"flags_quoting_userinfo_warnings_and_determinism", testParseCurlFlagsQuotingAndWarnings},
		{"round2_userinfo_flags_urlencode_and_sanitization", testParseCurlRound2Cases},
		{"round3_scheme_short_secrets_flags_and_urlencode", testParseCurlRound3Cases},
		{"round4_root_cause_authority_and_nf", testParseCurlRound4Cases},
		{"round5_templates_n1_n2_and_oracle", testParseCurlRound5Cases},
		{"size_limit_and_invalid_inputs", testParseCurlLimitsAndInvalid},
	} {
		t.Run(sub.name, func(t *testing.T) {
			t.Parallel()
			sub.fn(t)
		})
	}
}

type parseCurlCase struct {
	name        string
	cmd         string
	wantMethod  string
	wantURL     string
	wantBody    string
	wantKind    string
	wantAuth    string
	wantDropped []string
	wantPending int
}

func parseCurlCases() []parseCurlCase {
	pass := curlTestSecret("basic")
	return []parseCurlCase{
		{
			name:       "simple_get_with_line_continuation_and_comment",
			cmd:        "curl \\\n  # comment\n  'https://api.example.com/v1/items?page=2'",
			wantMethod: http.MethodGet,
			wantURL:    "https://api.example.com/v1/items",
		},
		{
			name:       "json_post_with_headers_and_compressed",
			cmd:        `curl -X POST --compressed -H 'Content-Type: application/json' -d '{"ok":1}' https://api.example.com/v1/items`,
			wantMethod: http.MethodPost,
			wantURL:    "https://api.example.com/v1/items",
			wantBody:   `{"ok":1}`,
			wantKind:   BodyJSON,
		},
		{
			name:       "data_urlencode_infers_post_and_form",
			cmd:        `curl --data-urlencode 'name=alice smith' --data-urlencode 'role=admin' https://api.example.com/form`,
			wantMethod: http.MethodPost,
			wantURL:    "https://api.example.com/form",
			wantKind:   BodyFormURLEncoded,
		},
		{
			name:       "multipart_form",
			cmd:        `curl -F 'field=val' -F 'file=@report.pdf' https://api.example.com/upload`,
			wantMethod: http.MethodPost,
			wantURL:    "https://api.example.com/upload",
			wantKind:   BodyMultipart,
		},
		{
			name:        "basic_auth_user_flag",
			cmd:         `curl -u alice:` + pass + ` https://api.example.com/me`,
			wantMethod:  http.MethodGet,
			wantURL:     "https://api.example.com/me",
			wantAuth:    AuthBasic,
			wantPending: 1,
		},
		{
			name:        "unknown_flags_dropped_without_values",
			cmd:         `curl --retry 3 --unknown-flag=secret_flag_val -L -k -m 15 https://api.example.com/health`,
			wantMethod:  http.MethodGet,
			wantURL:     "https://api.example.com/health",
			wantDropped: []string{"--retry", "--unknown-flag"},
		},
		{
			name:       "shell_metacharacters_stay_plain_text",
			cmd:        `curl -X POST -H 'Content-Type: text/plain' -H "X-Cmd: $(whoami)" -d 'a=` + "`id`" + `; rm -rf / | cat' 'https://api.example.com/echo'`,
			wantMethod: http.MethodPost,
			wantURL:    "https://api.example.com/echo",
			wantBody:   "a=`id`; rm -rf / | cat",
			wantKind:   BodyText,
		},
	}
}

func testParseCurlTableAndMetachars(t *testing.T) {
	t.Helper()
	cases := parseCurlCases()
	for i := range cases {
		tc := &cases[i]
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			assertParseCurlCase(t, tc)
		})
	}
}

func assertParseCurlCase(t *testing.T, tc *parseCurlCase) {
	t.Helper()
	res, err := ParseCurl(tc.cmd)
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	ht, ok := httpTargetOf(&res.Request)
	if !ok {
		t.Fatalf("expected HTTPTarget")
	}
	if ht.Method != tc.wantMethod || ht.URL != tc.wantURL {
		t.Fatalf("got (%q, %q), want (%q, %q)", ht.Method, ht.URL, tc.wantMethod, tc.wantURL)
	}
	assertParseCurlBodyAndAuth(t, &res, &ht, tc)
}

func assertParseCurlBodyAndAuth(t *testing.T, res *ParseCurlResult, ht *HTTPTarget, tc *parseCurlCase) {
	t.Helper()
	if tc.wantKind != "" && (ht.Body == nil || ht.Body.Kind != tc.wantKind) {
		t.Fatalf("body = %+v, want kind %q", ht.Body, tc.wantKind)
	}
	if tc.wantBody != "" && (ht.Body == nil || ht.Body.Text != tc.wantBody) {
		t.Fatalf("body = %+v, want text %q", ht.Body, tc.wantBody)
	}
	assertParseCurlAuthAndFlags(t, res, tc)
}

func assertParseCurlAuthAndFlags(t *testing.T, res *ParseCurlResult, tc *parseCurlCase) {
	t.Helper()
	if tc.wantAuth != "" && (res.Request.Auth == nil || res.Request.Auth.Type != tc.wantAuth) {
		t.Fatalf("auth = %+v, want %q", res.Request.Auth, tc.wantAuth)
	}
	if diff := cmp.Diff(tc.wantDropped, res.DroppedFlags); diff != "" {
		t.Fatalf("dropped flags mismatch (-want +got):\n%s", diff)
	}
	if tc.wantPending > 0 && len(res.PendingSecrets) < tc.wantPending {
		t.Fatalf("pending secrets = %d, want >= %d", len(res.PendingSecrets), tc.wantPending)
	}
}

func testParseCurlPlantedSecrets(t *testing.T) {
	t.Helper()
	sentinel := curlTestSecret("planted")
	b64 := base64.StdEncoding.EncodeToString([]byte("bob:" + sentinel))
	cmds := []string{
		`curl -H "Authorization: Bearer ` + sentinel + `" https://api.example.com/a`,
		`curl -H "Authorization: Basic ` + b64 + `" https://api.example.com/b`,
		`curl -H "X-Api-Key: ` + sentinel + `" https://api.example.com/c`,
		`curl -u bob:` + sentinel + ` https://api.example.com/d`,
		`curl "https://api.example.com/e?api_key=` + sentinel + `"`,
		`curl https://alice:` + sentinel + `@api.example.com/userinfo`,
		`curl -d 'user=bob&password=` + sentinel + `' https://api.example.com/form`,
		`curl -d '{"password":"` + sentinel + `","token":"` + sentinel + `","api_key":"` + sentinel + `","secret":"` + sentinel + `","client_secret":"` + sentinel + `"}' https://api.example.com/json`,
	}
	for _, cmd := range cmds {
		assertParsedSecretClean(t, cmd, sentinel, b64)
	}
}

func assertParsedSecretClean(t *testing.T, cmd, sentinel, b64 string) {
	t.Helper()
	res, err := ParseCurl(cmd)
	if err != nil {
		t.Fatalf("ParseCurl(%q): %v", cmd, err)
	}
	if len(res.PendingSecrets) == 0 {
		t.Fatalf("expected pending secret for %q", cmd)
	}
	rawYAML, merr := MarshalRequest(&res.Request)
	if merr != nil {
		t.Fatalf("MarshalRequest: %v", merr)
	}
	if strings.Contains(string(rawYAML), sentinel) || strings.Contains(string(rawYAML), b64) {
		t.Fatalf("planted sentinel leaked into parsed request YAML for %q", cmd)
	}
	if ht, ok := httpTargetOf(&res.Request); ok {
		if u, uerr := url.Parse(ht.URL); uerr == nil && u.User != nil {
			t.Fatalf("URL userinfo was not stripped: %q", ht.URL)
		}
	}
}

func testParseCurlFlagsQuotingAndWarnings(t *testing.T) {
	t.Helper()
	pass := curlTestSecret("grp")
	res1, err := ParseCurl(`curl -sSL -suser:` + pass + ` https://api.example.com/g`)
	if err != nil {
		t.Fatalf("grouped flags ParseCurl: %v", err)
	}
	if diff := cmp.Diff([]string{"-s", "-S", "-s"}, res1.DroppedFlags); diff != "" {
		t.Fatalf("grouped DroppedFlags mismatch (-want +got):\n%s", diff)
	}
	if res1.Request.Auth == nil || res1.Request.Auth.Username != "ser" {
		t.Fatalf("expected -suser:pass to parse -u ser:pass, got %+v", res1.Request.Auth)
	}
	resEq, err := ParseCurl(`curl -s=secretval -=foo https://api.example.com/eq`)
	if err != nil {
		t.Fatalf("equals short flag ParseCurl: %v", err)
	}
	if diff := cmp.Diff([]string{"-s"}, resEq.DroppedFlags); diff != "" {
		t.Fatalf("equals DroppedFlags mismatch (-want +got):\n%s", diff)
	}
	testParseCurlWarningsAndQuery(t)
	res3, err := ParseCurl(`curl -d "{\"msg\":\"a\nb\"}" https://api.example.com/j`)
	if err != nil {
		t.Fatalf("double-quote JSON ParseCurl: %v", err)
	}
	ht3, _ := httpTargetOf(&res3.Request)
	if ht3.Body == nil || ht3.Body.Kind != BodyJSON || ht3.Body.Text != `{"msg":"a\nb"}` {
		t.Fatalf("double-quote body = %+v", ht3.Body)
	}
}

func testParseCurlWarningsAndQuery(t *testing.T) {
	t.Helper()
	res2, err := ParseCurl(`curl x.example/h?z=1&a=2 -o out.txt -k -d @payload.bin second.example/x`)
	if err != nil {
		t.Fatalf("warnings ParseCurl: %v", err)
	}
	ht2, _ := httpTargetOf(&res2.Request)
	if ht2.URL != "https://x.example/h" {
		t.Fatalf("url = %q, want https://x.example/h", ht2.URL)
	}
	if len(ht2.Query) != 2 || ht2.Query[0].Key != "z" || ht2.Query[1].Key != "a" {
		t.Fatalf("non-deterministic query order: %+v", ht2.Query)
	}
	joinedWarn := strings.Join(res2.Warnings, "\n")
	for _, want := range []string{"verify_tls=false", "@payload.bin", "dropped output/upload flag -o", "multiple URLs"} {
		if !strings.Contains(joinedWarn, want) {
			t.Fatalf("missing warning %q in %q", want, joinedWarn)
		}
	}
}

func testParseCurlLimitsAndInvalid(t *testing.T) {
	t.Helper()
	oversized := "curl https://example.com/" + strings.Repeat("a", MaxCurlBytes)
	if _, err := ParseCurl(oversized); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("oversized code = %v, want limit_exceeded", errcode.CodeOf(err))
	}
	for _, bad := range []string{
		"", "   ", "curl 'unterminated", "curl \"unterminated", "wget https://example.com",
		`curl -H $'X-Bad: a\x0db' https://example.com`,
		`curl -H $'X-Bad: a\x0ab' https://example.com`,
		`curl -H $'X-Bad: a\x00b' https://example.com`,
		`curl $'https://example.com/\x0a'`,
	} {
		if _, err := ParseCurl(bad); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("ParseCurl(%q) code = %v, want invalid", bad, errcode.CodeOf(err))
		}
	}

	// H4 + M2: ValidateRequest rejects URL userinfo and CR/LF/NUL in URL and headers.
	userinfoReq := &Request{
		Schema: 1, Name: "u", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "https://alice:" + curlTestSecret("url") + "@example.com"},
	}
	if err := ValidateRequest(userinfoReq); errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("ValidateRequest userinfo code = %v, want contains_secret", errcode.CodeOf(err))
	}
	crlfReq := &Request{
		Schema: 1, Name: "c", Protocol: ProtocolHTTP,
		Target: &HTTPTarget{Method: http.MethodGet, URL: "https://example.com", Headers: []KeyValue{{Key: "X-A", Value: "a\r\nb"}}},
	}
	if err := ValidateRequest(crlfReq); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateRequest CRLF code = %v, want invalid", errcode.CodeOf(err))
	}
}

func TestAPIE14ExportCurlNoRealSecret(t *testing.T) {
	t.Parallel()
	planted := curlTestSecret("export")
	files := newMemFiles()
	files.data[".fugue/api/environments/prod.yaml"] = "schema: 1\nname: prod\nenv_label: prod\nvariables:\n  - name: host\n    value: api.example.com\n  - name: api_token\n    secret: true\n    secret_ref: tok_ref\n    secret_scope: workspace\n"
	files.data[".fugue/api/post.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000010\nname: Post\nprotocol: http\ntarget:\n  method: POST\n  url: https://{{host}}/v1/{{api_token}}abc\n  query:\n    - key: api_key\n      value: \"{{api_token}}\"\n  headers:\n    - key: X-Bang\n      value: \"{{api_token}}!ok$1`id`\\\"q\"\n  body:\n    kind: text\n    text: \"line1\\n{{api_token}}!end\"\n  settings:\n    timeout_seconds: 15\n    follow_redirects: true\n    verify_tls: false\nauth:\n  type: bearer\n  token: \"{{api_token}}\"\n"

	sec := &countingSecretPort{values: map[string]string{"tok_ref": planted}}
	svc, err := New(&Options{Files: files, Secrets: sec})
	if err != nil {
		t.Fatalf("New: %v", err)
	}

	out, err := svc.ExportCurl(t.Context(), testWSID, "", ".fugue/api/post.request.yaml", nil, "prod")
	if err != nil {
		t.Fatalf("ExportCurl: %v", err)
	}
	if sec.calls.Load() != 0 {
		t.Fatalf("ExportCurl must never open secrets, got %d calls", sec.calls.Load())
	}
	if strings.Contains(out.Command, planted) {
		t.Fatal("planted secret sentinel leaked into ExportCurl command")
	}
	for _, want := range []string{"${api_token}abc", "'!'", `\$1`, "\\`id\\`", `\"q`, "https://api.example.com/v1/", "-L -k -m 15"} {
		if !strings.Contains(out.Command, want) {
			t.Fatalf("expected %q in exported command %q", want, out.Command)
		}
	}
}

func FuzzAPIE14ParseCurl(f *testing.F) {
	fuzzBearer := "Bearer " + curlTestSecret("fuzzb")
	fuzzUserURL := "https://alice:" + curlTestSecret("fuzzu") + "@example.com/x"
	fuzzUser := "alice:" + curlTestSecret("fuzzp")
	fuzzTok := curlTestSecret("fuzzt")
	for _, seed := range []string{
		"curl https://example.com",
		`curl -X POST -H 'Authorization: ` + fuzzBearer + `' -d '{"a":1}' https://example.com/api`,
		`curl --unknown=secretflag -u ` + fuzzUser + ` -F 'a=@b.txt' 'https://example.com/?token=` + fuzzTok + `'`,
		`curl -H "X-Cmd: $(id)" 'https://example.com/a'`,
		`curl ` + fuzzUserURL,
		`curl //@`,
		bareSlashSlashAt,
		`0.@/@`,
		`{{proto}}://u:p@h`,
		`{{x}}{{y}}://u:p@h`,
		`{{base}}//u:p@h`,
		`u:p@h/x`,
		`u:p@localhost:8080/x`,
		`//u:p@h`,
		`https:/u:p@h`,
		`a:b@c`,
		`{{t}}/u:PW@h`,
		`{{t}}/{{u}}@h`,
		`{{base}}/{{v}}/a@b`,
		`http{{s}}/u:PWXYZ@h`,
		`x{{t}}/u:PWXYZ@h`,
		`curl https://h/AKIAIOSFODNN7EXAMPLE/%41KIAIOSFODNN7EXAMPLE`, // seed_fug399_escaped_path_name
		`secret://00`, // seed_fug399_url_secret_in_name
		`{{A}}:{{A}@h`,
		`p{x}wQQ:p{x}wQQ@h`,
		`curl -s=secretval -=foo https://example.com`,
		`curl 'unterminated`,
		"",
	} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, raw string) {
		res1, err := ParseCurl(raw)
		if err != nil {
			return
		}
		res2, err2 := ParseCurl(raw)
		if err2 != nil {
			t.Fatalf("non-deterministic error on second ParseCurl: %v", err2)
		}
		if diff := cmp.Diff(res1, res2); diff != "" {
			t.Fatalf("non-deterministic ParseCurl output (-1 +2):\n%s", diff)
		}
		assertFuzzCurlInvariants(t, raw, &res1)
	})
}

func assertFuzzCurlInvariants(t *testing.T, rawInput string, res *ParseCurlResult) {
	t.Helper()
	for _, df := range res.DroppedFlags {
		assertFuzzDroppedFlag(t, df)
	}
	ht, ok := httpTargetOf(&res.Request)
	if !ok {
		t.Fatal("expected HTTPTarget")
	}
	if independentOracleHasUserinfo(ht.URL) {
		t.Fatalf("independent oracle detected URL userinfo leaked into draft URL: %q", ht.URL)
	}
	// The Name is built from the cleaned URL alone (FUG-399 R3). This holds
	// even when the URL itself contains the password text.
	if want := deriveRequestName(ht.Method, ht.URL); res.Request.Name != want {
		t.Fatalf("Name %q, want %q derived from the cleaned URL %q", res.Request.Name, want, ht.URL)
	}
	if res.Request.Auth != nil {
		if err := validateAuthUsername(res.Request.Auth.Username); err != nil {
			t.Fatalf("invalid Auth.Username %q: %v", res.Request.Auth.Username, err)
		}
	}
	if ValidateRequest(&res.Request) == nil {
		assertFuzzDraftNoUserinfoPass(t, rawInput, &res.Request)
	}
	if strings.ContainsAny(ht.URL, "\r\n\x00") {
		t.Fatalf("URL contains CR/LF/NUL")
	}
	for _, h := range ht.Headers {
		if strings.ContainsAny(h.Key+h.Value, "\r\n\x00") {
			t.Fatalf("header %q contains CR/LF/NUL", h.Key)
		}
	}
}

var oracleSchemeRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:[/\\]`)

func oracleNormalizeVariants(rawURL string) []string {
	vs, _ := oracleNormalizeVariantsColon(rawURL)
	return vs
}

// oracleNormalizeVariantsColon also reports, per variant, whether it counts
// as userinfo only in the password shape (a ":" before the "@"). The "" and
// "https:" expansions can merge or invent slashes; "a" and "/" count on any
// non-empty userinfo.
func oracleNormalizeVariantsColon(rawURL string) (out []string, needColon []bool) {
	cleaned := strings.Map(func(r rune) rune {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return -1
		}
		return r
	}, strings.TrimSpace(rawURL))
	slashAfterTemplate := false
	for _, m := range varRefValidRe.FindAllStringIndex(cleaned, -1) {
		if m[1] < len(cleaned) && (cleaned[m[1]] == '/' || cleaned[m[1]] == '\\') {
			slashAfterTemplate = true
		}
	}
	for _, repl := range []string{"a", "", "/"} {
		if repl == "/" && slashAfterTemplate {
			continue // "{{base}}/x" is a path, not "//x" (FUG-387 L2)
		}
		v := varRefValidRe.ReplaceAllString(cleaned, repl)
		out = append(out, v)
		needColon = append(needColon, repl == "")
	}
	if prefix, ok := oracleLeadingTemplateSingleSlash(cleaned); ok {
		// "{{t}}/u:PW@h" with t="https:" is "https:/u:PW@h" to curl (FUG-399).
		// Only the leading template becomes the scheme; the rest are "a".
		loc := varRefValidRe.FindStringIndex(cleaned)
		scheme := "https:"
		if prefix > 0 {
			scheme = ":" // "http{{s}}/..." with s=":"
		}
		v := cleaned[:loc[0]] + scheme + varRefValidRe.ReplaceAllString(cleaned[loc[1]:], "a")
		out = append(out, v)
		needColon = append(needColon, true)
	}
	return out, needColon
}

var oracleSchemePrefixRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*`)

// oracleLeadingTemplateSingleSlash: the first template starts the input, or
// follows a scheme-like literal prefix, and a single "/" or "\\" follows it.
// It returns the prefix length too.
func oracleLeadingTemplateSingleSlash(cleaned string) (prefix int, ok bool) {
	if loc := oracleSchemePrefixRe.FindStringIndex(cleaned); loc != nil {
		prefix = loc[1]
	}
	loc := varRefValidRe.FindStringIndex(cleaned)
	if loc == nil || loc[0] != prefix || loc[1] >= len(cleaned) {
		return 0, false
	}
	return prefix, oracleSingleSlash(cleaned[loc[1]:])
}

func oracleSingleSlash(rest string) bool {
	return (rest[0] == '/' || rest[0] == '\\') && (len(rest) < 2 || (rest[1] != '/' && rest[1] != '\\'))
}

func oracleSlashLimit(variant int) int {
	if variant <= 1 {
		return 1 << 30
	}
	return 2
}

func oracleCutAuth(rest string) string {
	if end := strings.IndexAny(rest, "/?#"); end >= 0 {
		return rest[:end]
	}
	return rest
}

// oracleSkipTwoSlashes skips up to limit slash or backslash bytes. A template
// that expands to nothing can merge a host slash with the path, so only the
// non-empty expansion ("a", variant 0) skips an unbounded run.
func oracleSkipTwoSlashes(v string, from, limit int) string {
	i := from
	for i < len(v) && i-from < limit && (v[i] == '/' || v[i] == '\\') {
		i++
	}
	return strings.TrimLeft(oracleCutAuth(v[i:]), `\`)
}

func oracleAuthority(v string, limit int) (auth, withScheme string, ok bool) {
	if v == "" {
		return "", "", false
	}
	switch {
	case oracleSchemeRe.MatchString(v):
		return oracleSkipTwoSlashes(v, strings.IndexByte(v, ':')+1, limit), v, true
	case (len(v) >= 2 && (v[0] == '/' || v[0] == '\\') && (v[1] == '/' || v[1] == '\\')):
		return oracleSkipTwoSlashes(v, 0, limit), v, true
	case v[0] == '/' || v[0] == '?' || v[0] == '#':
		return "", v, false
	default:
		return oracleCutAuth(v), "https://" + v, true
	}
}

// oracleTemplateOnlyUserinfo: "{{A}}\\\\\\@0" expands to "a\\\\\\@0" in the "a" variant. The
// userinfo is then the template's own value plus backslashes: no literal
// text can be a secret, and the product treats a leading template followed by
// slashes as a scheme-like prefix. Narrow on purpose: the input starts with a
// template, v starts with the "a" expansion, and the userinfo is exactly "a"
// followed only by backslashes.
func oracleTemplateOnlyUserinfo(rawURL, v, auth string, at int) bool {
	return strings.HasPrefix(strings.TrimSpace(rawURL), "{{") && strings.HasPrefix(v, "a") &&
		strings.Trim(auth[:at], `\`) == "a" && strings.HasPrefix(auth, "a")
}

func independentOracleHasUserinfo(rawURL string) bool {
	vs, needColon := oracleNormalizeVariantsColon(rawURL)
	for vi, v := range vs {
		auth, withScheme, ok := oracleAuthority(v, oracleSlashLimit(vi))
		if at := strings.LastIndexByte(auth, '@'); ok && at > 0 && !oracleTemplateOnlyUserinfo(rawURL, v, auth, at) {
			// The "" expansion can merge slashes around an empty template;
			// it counts only when the userinfo has a ":" (password shape).
			if !needColon[vi] || strings.ContainsRune(auth[:at], ':') {
				return true
			}
		}
		if u, err := url.Parse(withScheme); err == nil && u.User != nil && u.User.String() != "" {
			return true
		}
	}
	return false
}

func independentOracleExtractUserPass(rawURL string) (user, pass string, hasUser bool) {
	for vi, v := range oracleNormalizeVariants(rawURL) {
		auth, withScheme, ok := oracleAuthority(v, oracleSlashLimit(vi))
		if ok {
			if at := strings.LastIndexByte(auth, '@'); at >= 0 {
				u, p, _ := strings.Cut(auth[:at], ":")
				return u, p, true
			}
		}
		if u, err := url.Parse(withScheme); err == nil && u.User != nil {
			p, _ := u.User.Password()
			return u.User.Username(), p, true
		}
	}
	return "", "", false
}

func assertFuzzDraftNoUserinfoPass(t *testing.T, rawInput string, req *Request) {
	t.Helper()
	tokens, err := tokenizeCurl(rawInput)
	if err != nil {
		return
	}
	trimmed, err := consumeCurlPrefix(tokens)
	if err != nil {
		return
	}
	st, err := parseCurlTokens(trimmed)
	if err != nil {
		return
	}
	ht, _ := httpTargetOf(req)
	fields := collectDraftNonTemplateValues(req, &ht)
	// Only the URL the importer picked becomes the request. Checking st.url
	// as well reported false leaks when --url and a positional URL differ.
	assertNoPassLeakForURL(t, pickCurlURL(st), req, &ht, fields, st)
}

func assertOracleAgreement(t *testing.T, urlTok string) {
	t.Helper()
	if urlTok != "" && independentOracleHasUserinfo(urlTok) {
		if _, _, _, hu := extractURLUserinfo(urlTok); !hu && !hasCurlStyleUserinfo(urlTok) {
			t.Fatalf("independent oracle detected userinfo in %q but neither extractURLUserinfo nor hasCurlStyleUserinfo caught it", urlTok)
		}
	}
}

// skipFuzzPassword: short and whole-template passwords cannot be
// substring-tested reliably. A password with braces is skipped only when it is
// a torn piece of a template that really appears in the input ("{{A}" in
// "{{A}}:{{A}@h"); literal braces such as "p{x}wQQ" or "{{A" stay checked.
func skipFuzzPassword(pass, urlTok string) bool {
	if len(pass) < 4 || varRefExact.MatchString(pass) {
		return true
	}
	if !strings.ContainsAny(pass, "{}") {
		return false
	}
	clean, _ := stripControls(urlTok)
	for _, m := range varRefValidRe.FindAllString(clean, -1) {
		if strings.Contains(m, pass) || strings.Contains(pass, m) {
			return true
		}
	}
	return false
}

func assertNoPassLeakForURL(t *testing.T, urlTok string, req *Request, ht *HTTPTarget, fields []string, st *curlState) {
	t.Helper()
	if urlTok == "" {
		return
	}
	assertOracleAgreement(t, urlTok)
	user, pass, hasUser := independentOracleExtractUserPass(urlTok)
	if !hasUser || skipFuzzPassword(pass, urlTok) {
		return
	}
	assertNoPassInAuthUsername(t, req, st, user, pass)
	// The Name is "<METHOD> <host><path>"; the method and the separating space
	// are fixed text, so a password like " 000" must not match across them
	// when the host is "000" (FUG-439). Everything after the prefix is checked.
	nameRest := strings.TrimPrefix(req.Name, ht.Method+" ")
	if !strings.Contains(ht.URL, pass) && strings.Contains(nameRest, pass) {
		t.Fatalf("userinfo password %q leaked into Name %q", pass, req.Name)
	}
	for _, val := range fields {
		if strings.Contains(val, pass) {
			t.Fatalf("userinfo password %q leaked into draft field %q", pass, val)
		}
	}
}

func collectDraftNonTemplateValues(req *Request, ht *HTTPTarget) []string {
	var out []string
	stripTmpl := func(s string) string { return varRefSpanRe.ReplaceAllString(s, "") }
	out = append(out, stripTmpl(req.Description))
	if req.Auth != nil {
		out = append(out, stripTmpl(req.Auth.Password), stripTmpl(req.Auth.Token), stripTmpl(req.Auth.APIKeyName), stripTmpl(req.Auth.APIKeyValue))
	}
	for _, q := range ht.Query {
		out = append(out, stripTmpl(q.Key), stripTmpl(q.Value))
	}
	for _, h := range ht.Headers {
		out = append(out, stripTmpl(h.Key), stripTmpl(h.Value))
	}
	if ht.Body != nil {
		out = append(out, stripTmpl(ht.Body.Text), stripTmpl(ht.Body.FilePath))
		for _, kv := range ht.Body.Form {
			out = append(out, stripTmpl(kv.Key), stripTmpl(kv.Value))
		}
		for _, mp := range ht.Body.Multipart {
			out = append(out, stripTmpl(mp.Name), stripTmpl(mp.Value), stripTmpl(mp.FilePath))
		}
	}
	return out
}

func assertFuzzDroppedFlag(t *testing.T, df string) {
	t.Helper()
	if strings.Contains(df, "=") {
		t.Fatalf("dropped flag %q contains '=' value", df)
	}
	if !strings.Contains(df, "[secret:") && strings.HasPrefix(df, "-") && !strings.HasPrefix(df, "--") && len([]rune(df)) > 2 {
		t.Fatalf("short dropped flag %q contains attached value", df)
	}
}

// TestParseCurl_FUG439_PasswordEqualsSpaceHost: the password " 000" equals the
// separator space plus the host "000" of the derived Name "GET 000". Nothing
// leaks: the Name comes from the URL after userinfo removal. The assertions
// check every derived field, and the fuzz oracle must accept this shape.
func TestParseCurl_FUG439_PasswordEqualsSpaceHost(t *testing.T) {
	t.Parallel()
	const raw = "curl 'a: 000@000'"
	res, err := ParseCurl(raw)
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	ht, _ := httpTargetOf(&res.Request)
	if res.Request.Name != "GET 000" || ht.URL != "https://000" {
		t.Fatalf("Name %q URL %q, want %q %q", res.Request.Name, ht.URL, "GET 000", "https://000")
	}
	if res.Request.Auth == nil || res.Request.Auth.Username != "a" || res.Request.Auth.Password != "{{basic_password}}" {
		t.Fatalf("auth = %+v, want username a and a templated password", res.Request.Auth)
	}
	for _, w := range res.Warnings {
		if strings.Contains(w, " 000") {
			t.Fatalf("warning carries the password: %q", w)
		}
	}
	assertFuzzCurlInvariants(t, raw, &res)
}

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
		if _, err := ParseCurl(raw); err != nil {
			t.Logf("ParseCurl(%q): %v", raw, err) // an error is fine; a panic is not
		}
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
	if !strings.Contains(user, pass) && strings.Contains(req.Auth.Username, pass) {
		t.Fatalf("userinfo password %q leaked into Auth.Username %q", pass, req.Auth.Username)
	}
}

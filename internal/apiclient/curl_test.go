package apiclient

import (
	"encoding/base64"
	"net/http"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestAPIE14ParseCurlTableAndSecurity(t *testing.T) {
	t.Parallel()
	t.Run("table_and_metacharacters", func(t *testing.T) {
		t.Parallel()
		testParseCurlTableAndMetachars(t)
	})
	t.Run("planted_secret_sentinel_extracted_everywhere", func(t *testing.T) {
		t.Parallel()
		testParseCurlPlantedSecrets(t)
	})
	t.Run("size_limit_and_invalid_inputs", func(t *testing.T) {
		t.Parallel()
		testParseCurlLimitsAndInvalid(t)
	})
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
	return []parseCurlCase{
		{
			name:       "simple_get_with_line_continuation",
			cmd:        "curl \\\n  'https://api.example.com/v1/items?page=2'",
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
			cmd:         `curl -u alice:supersecret99 https://api.example.com/me`,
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
			cmd:        `curl -X POST -H "X-Cmd: $(whoami)" -d 'a=` + "`id`" + `; rm -rf / | cat' 'https://api.example.com/echo'`,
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
		t.Fatalf("body.Text = %q, want %q", ht.Body.Text, tc.wantBody)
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
	const sentinel = "sk-live-curl-planted-sentinel-424242"
	b64 := base64.StdEncoding.EncodeToString([]byte("bob:" + sentinel))
	cmds := []string{
		`curl -H "Authorization: Bearer ` + sentinel + `" https://api.example.com/a`,
		`curl -H "Authorization: Basic ` + b64 + `" https://api.example.com/b`,
		`curl -H "X-Api-Key: ` + sentinel + `" https://api.example.com/c`,
		`curl -u bob:` + sentinel + ` https://api.example.com/d`,
		`curl "https://api.example.com/e?api_key=` + sentinel + `"`,
		`curl -d '{"key":"` + sentinel + `"}' https://api.example.com/f`,
	}
	for _, cmd := range cmds {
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
			t.Fatalf("planted sentinel leaked into parsed request YAML")
		}
	}
}

func testParseCurlLimitsAndInvalid(t *testing.T) {
	t.Helper()
	oversized := "curl https://example.com/" + strings.Repeat("a", MaxCurlBytes)
	if _, err := ParseCurl(oversized); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("oversized code = %v, want limit_exceeded", errcode.CodeOf(err))
	}
	for _, bad := range []string{"", "   ", "curl 'unterminated", "curl \"unterminated", "wget https://example.com"} {
		if _, err := ParseCurl(bad); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("ParseCurl(%q) code = %v, want invalid", bad, errcode.CodeOf(err))
		}
	}
}

func TestAPIE14ExportCurlNoRealSecret(t *testing.T) {
	t.Parallel()
	const planted = "sk-live-export-planted-sentinel-9999"
	files := newMemFiles()
	files.data[".fugue/api/environments/prod.yaml"] = "schema: 1\nname: prod\nenv_label: prod\nvariables:\n  - name: host\n    value: api.example.com\n  - name: api_token\n    secret: true\n    secret_ref: tok_ref\n    secret_scope: workspace\n"
	files.data[".fugue/api/post.request.yaml"] = "schema: 1\nid: 01950000-0000-7000-8000-000000000010\nname: Post\nprotocol: http\ntarget:\n  method: POST\n  url: https://{{host}}/v1/items\n  query:\n    - key: api_key\n      value: \"{{api_token}}\"\n  headers:\n    - key: Content-Type\n      value: application/json\n  body:\n    kind: json\n    text: '{\"ok\":true}'\n  settings:\n    timeout_seconds: 15\n    follow_redirects: true\n    verify_tls: false\nauth:\n  type: bearer\n  token: \"{{api_token}}\"\n"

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
	if !strings.Contains(out.Command, "$api_token") || !strings.Contains(out.Command, "https://api.example.com/v1/items") || !strings.Contains(out.Command, "-L -k -m 15") {
		t.Fatalf("unexpected exported command %q", out.Command)
	}
}

func FuzzAPIE14ParseCurl(f *testing.F) {
	for _, seed := range []string{
		"curl https://example.com",
		`curl -X POST -H 'Authorization: Bearer sk-live-fuzz-1234567890' -d '{"a":1}' https://example.com/api`,
		`curl --unknown=val -u user:pass -F 'a=@b.txt' 'https://example.com/?token=abc'`,
		`curl -H "X-Cmd: $(id)" 'https://example.com/a'`,
		`curl 'unterminated`,
		"",
	} {
		f.Add(seed)
	}
	f.Fuzz(func(_ *testing.T, raw string) {
		const planted = "sk-live-fuzz-sentinel-00001111"
		res, err := ParseCurl(raw)
		if err != nil {
			if strings.Contains(err.Error(), planted) {
				panic("secret leaked in error")
			}
			return
		}
		if res.Request.Protocol != ProtocolHTTP {
			panic("unexpected protocol")
		}
	})
}

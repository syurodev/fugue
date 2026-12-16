package apiclient

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

type customTarget struct{ proto string }

func (c customTarget) Protocol() string { return c.proto }

func TestAPIResolverBodiesAuthAndTargets(t *testing.T) {
	t.Parallel()
	assertMultipartAndFormResolution(t)
	assertAuthTypesDisplayAndSend(t)
	assertHTTPTargetVariants(t)
	assertSendLookupErrors(t)
	assertRedactErrorAndDefaultNew(t)
}

func assertMultipartAndFormResolution(t *testing.T) {
	t.Helper()
	enabled := true
	disabled := false
	ignored := varRef("missing_ignored")
	expectedVal := "resolved"
	r := testResolver()
	req := &Request{
		Schema:    1,
		Name:      "Bodies",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "v", Value: expectedVal}},
		Target: HTTPTarget{
			Method: testMethodPOST,
			URL:    testVarBaseURL + "/upload",
			Body: &Body{
				Kind: BodyMultipart,
				Text: "hello {{v}}",
				Form: []KeyValue{
					{Key: "a", Value: "{{v}}", Enabled: &enabled},
					{Key: "b", Value: ignored, Enabled: &disabled},
				},
				Multipart: []MultipartPart{
					{Name: "field", Value: "{{v}}", Enabled: &enabled},
					{Name: "skip", Value: ignored, Enabled: &disabled},
					{Name: "file", FilePath: "payload.bin", Enabled: &enabled},
				},
			},
		},
	}
	assertMultipartIsEnabled(t)
	view, err := r.ResolveDisplay(req, nil, nil)
	if err != nil {
		t.Fatalf("ResolveDisplay multipart: %v", err)
	}
	if view.Body == nil || view.Body.Text != "hello "+expectedVal || view.Body.Form[0].Value != expectedVal || view.Body.Multipart[0].Value != expectedVal {
		t.Fatalf("unexpected resolved body: %+v", view.Body)
	}
	if view.Body.Form[1].Value != ignored || view.Body.Multipart[1].Value != ignored {
		t.Fatalf("disabled entries must not be substituted")
	}
	send, err := r.ResolveSend(t.Context(), "ws1", req, nil, nil, nil)
	if err != nil || send.BodyText.Reveal() != "hello "+expectedVal {
		t.Fatalf("ResolveSend body: len=%d err=%v", len(send.BodyText.Reveal()), err)
	}
}

func assertMultipartIsEnabled(t *testing.T) {
	t.Helper()
	enabled := true
	disabled := false
	if !(MultipartPart{}).IsEnabled() || !(MultipartPart{Enabled: &enabled}).IsEnabled() || (MultipartPart{Enabled: &disabled}).IsEnabled() {
		t.Fatalf("unexpected MultipartPart.IsEnabled behavior")
	}
}

func assertAuthTypesDisplayAndSend(t *testing.T) {
	t.Helper()
	planted := strings.Repeat("k", 14)
	r := testResolver()
	env := &Environment{
		Schema:   1,
		Name:     testEnvDev,
		EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: "u", Value: "alice"},
			{Name: testVarAPIToken, Secret: true, SecretRef: "ref_k"},
		},
	}
	secPort := fakeSecretPort{secrets: map[string]string{"ref_k": planted}}
	cases := []struct {
		name string
		auth *Auth
	}{
		{"basic", &Auth{Type: AuthBasic, Username: "{{u}}", Password: varRef(testVarAPIToken)}},
		{"bearer", &Auth{Type: AuthBearer, Token: varRef(testVarAPIToken)}},
		{"api_key", &Auth{Type: AuthAPIKey, APIKeyName: "X-Key", APIKeyIn: "header", APIKeyValue: varRef(testVarAPIToken)}},
	}
	for _, tc := range cases {
		req := &Request{
			Schema:   1,
			Name:     tc.name,
			Protocol: ProtocolHTTP,
			Auth:     tc.auth,
			Target:   HTTPTarget{Method: testMethodGET, URL: testVarBaseURL + "/" + tc.name},
		}
		disp, err := r.ResolveDisplay(req, nil, env)
		if err != nil || disp.Auth == nil || disp.Auth.Type != tc.auth.Type {
			t.Fatalf("%s ResolveDisplay: (%+v, %v)", tc.name, disp.Auth, err)
		}
		send, err := r.ResolveSend(t.Context(), "ws1", req, nil, env, secPort)
		if err != nil || send.Auth == nil || len(send.UsedSecrets) != 1 {
			t.Fatalf("%s ResolveSend: (%+v, len=%d, %v)", tc.name, send.Auth, len(send.UsedSecrets), err)
		}
	}
}

func assertHTTPTargetVariants(t *testing.T) {
	t.Helper()
	var nilHTTP *HTTPTarget
	if _, ok := httpTargetOf(&Request{Protocol: ProtocolHTTP, Target: nilHTTP}); !ok {
		t.Fatalf("expected nil *HTTPTarget to be accepted for http")
	}
	if _, ok := httpTargetOf(&Request{Protocol: ProtocolHTTP, Target: nil}); !ok {
		t.Fatalf("expected nil Target to be accepted for http")
	}
	if _, ok := httpTargetOf(&Request{Protocol: ProtocolHTTP, Target: &HTTPTarget{Method: testMethodGET}}); !ok {
		t.Fatalf("expected *HTTPTarget to be accepted")
	}
	if _, ok := httpTargetOf(&Request{Protocol: "ws", Target: customTarget{proto: "ws"}}); ok {
		t.Fatalf("expected custom target to be rejected")
	}
	r := NewResolver(nil, nil, nil)
	if _, err := r.ResolveDisplay(&Request{Protocol: "ws", Target: customTarget{proto: "ws"}}, nil, nil); errcode.CodeOf(err) != errcode.APIClientUnsupportedProtocol {
		t.Fatalf("expected unsupported_protocol, got %v", errcode.CodeOf(err))
	}
	if _, err := r.ResolveSend(t.Context(), "ws1", nil, nil, nil, nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("expected invalid for nil request, got %v", errcode.CodeOf(err))
	}
	if _, err := r.ResolveDisplay(nil, nil, nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("expected invalid for nil request, got %v", errcode.CodeOf(err))
	}
}

func assertSendLookupErrors(t *testing.T) {
	t.Helper()
	r := testResolver()
	env := &Environment{
		Schema:    1,
		Name:      testEnvDev,
		EnvLabel:  testEnvDev,
		Variables: []EnvVariable{{Name: testVarAPIToken, Secret: true, SecretRef: "missing_ref"}},
	}
	for _, u := range []string{"https://example.com/{{$unknown}}", "https://example.com/{{missing}}"} {
		req := &Request{Schema: 1, Name: "Err", Protocol: ProtocolHTTP, Target: HTTPTarget{Method: testMethodGET, URL: u}}
		if _, err := r.ResolveSend(t.Context(), "ws1", req, nil, env, nil); errcode.CodeOf(err) != errcode.APIClientMissingVariable {
			t.Fatalf("URL %s: got %v, want missing_variable", u, errcode.CodeOf(err))
		}
	}
	secReq := &Request{
		Schema:   1,
		Name:     "Sec",
		Protocol: ProtocolHTTP,
		Target: HTTPTarget{
			Method: testMethodGET,
			URL:    "https://example.com/a",
			Query:  []KeyValue{{Key: "k1", Value: varRef(testVarAPIToken)}, {Key: "k2", Value: varRef(testVarAPIToken)}},
		},
	}
	if _, err := r.ResolveSend(t.Context(), "ws1", secReq, nil, env, nil); errcode.CodeOf(err) != errcode.APIClientSecretNotFound {
		t.Fatalf("nil SecretPort: got %v, want secret_not_found", errcode.CodeOf(err))
	}
	if _, err := r.ResolveSend(t.Context(), "ws1", secReq, nil, env, fakeSecretPort{}); errcode.CodeOf(err) != errcode.APIClientSecretNotFound {
		t.Fatalf("missing secret: got %v, want secret_not_found", errcode.CodeOf(err))
	}
	// Cached secret reused across two references.
	planted := strings.Repeat("s", 14)
	send, err := r.ResolveSend(t.Context(), "ws1", secReq, nil, env, fakeSecretPort{secrets: map[string]string{"missing_ref": planted}})
	if err != nil || len(send.UsedSecrets) != 1 {
		t.Fatalf("expected cached secret reused once, got len=%d err=%v", len(send.UsedSecrets), err)
	}
}

func assertRedactErrorAndDefaultNew(t *testing.T) {
	t.Helper()
	sec := redact.NewSecret(strings.Repeat("q", 16))
	red := NewRedactor([]redact.Secret{sec})
	err := errcode.New(errcode.Internal, "boom "+sec.Reveal())
	redacted := red.RedactError(err)
	if strings.Contains(redacted, sec.Reveal()) {
		t.Fatalf("RedactError leaked secret")
	}
	if got := red.RedactError(nil); got != "" {
		t.Fatalf("RedactError(nil) = %q, want empty", got)
	}
	req := &Request{Schema: 1, Name: "DynSend", Protocol: ProtocolHTTP, Target: HTTPTarget{Method: testMethodGET, URL: "https://example.com/{{$uuid}}"}}
	if _, sendErr := testResolver().ResolveSend(t.Context(), "ws1", req, nil, nil, nil); sendErr != nil {
		t.Fatalf("ResolveSend dynamic $uuid: %v", sendErr)
	}
}

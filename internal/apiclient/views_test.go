package apiclient

import (
	"context"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/redact"
)

type fakeSecretPort struct {
	locked  bool
	secrets map[string]string
}

func (f fakeSecretPort) OpenSecret(_ context.Context, _, _, ref string) (redact.Secret, error) {
	if f.locked {
		return redact.Secret{}, errcode.New(errcode.APIClientVaultLocked, "locked")
	}
	v, ok := f.secrets[ref]
	if !ok {
		return redact.Secret{}, errcode.New(errcode.APIClientSecretNotFound, "missing")
	}
	return redact.NewSecret(v), nil
}

func TestAPIE04SecretViewsAndLockedVault(t *testing.T) {
	t.Parallel()
	planted := "planted-api-" + strings.Repeat("9", 12)
	r := testResolver()
	env := &Environment{
		Schema:   1,
		Name:     testEnvDev,
		EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: "base_url", Value: testVarBaseURL},
			{Name: testVarAPIToken, Secret: true, SecretRef: "my_token"},
		},
	}
	req := &Request{
		Schema:   1,
		Name:     "Me",
		Protocol: ProtocolHTTP,
		Auth:     &Auth{Type: AuthBearer, Token: varRef(testVarAPIToken)},
		Target: HTTPTarget{
			Method:  testMethodGET,
			URL:     "{{base_url}}/me",
			Headers: []KeyValue{{Key: testHeaderAuth, Value: bearerRef(testVarAPIToken)}},
		},
	}
	assertDisplayView(t, r, req, env)
	assertSendView(t, r, req, env, planted)
}

func assertDisplayView(t *testing.T, r *Resolver, req *Request, env *Environment) {
	t.Helper()
	display, err := r.ResolveDisplay(req, nil, env)
	if err != nil {
		t.Fatalf("ResolveDisplay: %v", err)
	}
	if display.URL != testVarBaseURL+"/me" {
		t.Fatalf("got URL %q", display.URL)
	}
	if display.Auth.Token != varRef(testVarAPIToken) {
		t.Fatalf("display view auth token did not keep placeholder")
	}
	if len(display.SecretVariables) != 1 || display.SecretVariables[0] != testVarAPIToken {
		t.Fatalf("unexpected display SecretVariables count: got %d, want 1", len(display.SecretVariables))
	}
}

func assertSendView(t *testing.T, r *Resolver, req *Request, env *Environment, planted string) {
	t.Helper()
	_, err := r.ResolveSend(t.Context(), "ws1", req, nil, env, fakeSecretPort{locked: true})
	if errcode.CodeOf(err) != errcode.APIClientVaultLocked || !strings.Contains(err.Error(), testVarAPIToken) {
		t.Fatalf("expected vault_locked naming api_token, got %v (%v)", errcode.CodeOf(err), err)
	}
	send, err := r.ResolveSend(t.Context(), "ws1", req, nil, env, fakeSecretPort{secrets: map[string]string{"my_token": planted}})
	if err != nil {
		t.Fatalf("ResolveSend: %v", err)
	}
	if len(send.UsedSecrets) != 1 || send.UsedSecrets[0].Reveal() != planted {
		t.Fatalf("expected planted secret in UsedSecrets")
	}
	if send.Auth.Token.Reveal() != planted || strings.Contains(send.Auth.Token.String(), planted) {
		t.Fatalf("unexpected SendView.Auth.Token handling")
	}
}

package apiclient

import (
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func syntheticScannerValue() string {
	return "sk-ant-" + "api03-" + strings.Repeat("a", 40)
}

func literalCredentialCases(planted string) []struct {
	name string
	req  Request
} {
	keyHeader := "X-Api-" + "Key"
	return []struct {
		name string
		req  Request
	}{
		{name: "auth.password literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Auth: &Auth{Type: AuthBasic, Username: "alice", Password: planted}}},
		{name: "auth.token literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Auth: &Auth{Type: AuthBearer, Token: planted}}},
		{name: "auth.api_key_value literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Auth: &Auth{Type: AuthAPIKey, APIKeyName: keyHeader, APIKeyValue: planted}}},
		{name: "header Authorization literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Target: HTTPTarget{Headers: []KeyValue{{Key: testHeaderAuth, Value: "Bearer " + planted}}}}},
		{name: "header X-Api-Key literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Target: HTTPTarget{Headers: []KeyValue{{Key: keyHeader, Value: planted}}}}},
		{name: "header Cookie literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Target: HTTPTarget{Headers: []KeyValue{{Key: "Cookie", Value: "session=" + planted}}}}},
		{name: "header Proxy-Authorization literal", req: Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Target: HTTPTarget{Headers: []KeyValue{{Key: "Proxy-Authorization", Value: "Basic " + planted}}}}},
	}
}

func TestAPIE03NoSecretsInFiles(t *testing.T) {
	t.Parallel()
	planted := syntheticScannerValue()
	for _, tc := range literalCredentialCases(planted) {
		err := ValidateRequest(&tc.req)
		if errcode.CodeOf(err) != errcode.APIClientContainsSecret {
			t.Fatalf("%s: expected contains_secret, got %v (%v)", tc.name, errcode.CodeOf(err), err)
		}
		if strings.Contains(err.Error(), planted) {
			t.Fatalf("%s: error leaked secret value", tc.name)
		}
	}
	bothEnv := Environment{
		Schema:   1,
		Name:     testEnvDev,
		EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: testVarToken, Secret: true, SecretRef: testVarAPIToken, Value: planted},
		},
	}
	if err := ValidateEnvironment(&bothEnv); errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("expected contains_secret when secret var has value, got %v (%v)", errcode.CodeOf(err), err)
	} else if strings.Contains(err.Error(), planted) {
		t.Fatalf("environment validation error leaked secret value")
	}
	noLabel := Environment{Schema: 1, Name: testEnvDev}
	if err := ValidateEnvironment(&noLabel); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("expected invalid when env_label missing, got %v (%v)", errcode.CodeOf(err), err)
	}
}

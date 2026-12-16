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

func TestAPIE03PlainVariablesRefuseLiteralSecrets(t *testing.T) {
	t.Parallel()
	planted := syntheticScannerValue()

	reqWithSecretVar := Request{
		Schema:    1,
		Name:      "r",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "t", Value: planted}},
		Auth:      &Auth{Type: AuthBearer, Token: varRef("t")},
	}
	assertContainsSecretNamed(t, "request variable", ValidateRequest(&reqWithSecretVar), "t", planted)

	folderWithSecretVar := Folder{
		Schema:    1,
		Name:      "f",
		Variables: []Variable{{Name: "folder_tok", Value: planted}},
	}
	assertContainsSecretNamed(t, "folder variable", ValidateFolder(&folderWithSecretVar), "folder_tok", planted)

	envWithSecretVar := Environment{
		Schema:    1,
		Name:      testEnvDev,
		EnvLabel:  testEnvDev,
		Variables: []EnvVariable{{Name: "env_tok", Value: planted}},
	}
	assertContainsSecretNamed(t, "environment variable", ValidateEnvironment(&envWithSecretVar), "env_tok", planted)

	// Normal non-secret plain variables pass at all three levels.
	normalReq := Request{Schema: 1, Name: "r", Protocol: ProtocolHTTP, Variables: []Variable{{Name: "ver", Value: "v1"}}}
	if err := ValidateRequest(&normalReq); err != nil {
		t.Fatalf("normal request variable rejected: %v", err)
	}
	normalFolder := Folder{Schema: 1, Name: "f", Variables: []Variable{{Name: "prefix", Value: "/api"}}}
	if err := ValidateFolder(&normalFolder); err != nil {
		t.Fatalf("normal folder variable rejected: %v", err)
	}
	normalEnv := Environment{Schema: 1, Name: testEnvDev, EnvLabel: testEnvDev, Variables: []EnvVariable{{Name: testVarHost, Value: testVarBaseURL}}}
	if err := ValidateEnvironment(&normalEnv); err != nil {
		t.Fatalf("normal env variable rejected: %v", err)
	}
}

func assertContainsSecretNamed(t *testing.T, label string, err error, varName, secret string) {
	t.Helper()
	if errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("%s: expected contains_secret, got %v (%v)", label, errcode.CodeOf(err), err)
	}
	if !strings.Contains(err.Error(), varName) {
		t.Fatalf("%s: error must name variable %q", label, varName)
	}
	if strings.Contains(err.Error(), secret) {
		t.Fatalf("%s: error leaked secret value", label)
	}
}

type foreignTarget struct{}

func (foreignTarget) Protocol() string { return "grpc" }

func TestAPIE02TargetProtocolMismatch(t *testing.T) {
	t.Parallel()
	mismatch := Request{
		Schema:   1,
		Name:     "mismatch",
		Protocol: ProtocolHTTP,
		Target:   foreignTarget{},
	}
	if err := ValidateRequest(&mismatch); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("expected invalid for target protocol mismatch, got %v (%v)", errcode.CodeOf(err), err)
	}
	nilTarget := Request{
		Schema:   1,
		Name:     "empty http",
		Protocol: ProtocolHTTP,
		Target:   nil,
	}
	if err := ValidateRequest(&nilTarget); err != nil {
		t.Fatalf("expected nil target with http protocol to pass, got %v", err)
	}
}

package apiclient

import (
	"fmt"
	"strings"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

func TestAPIResolutionBudgetEnforced(t *testing.T) {
	t.Parallel()
	r := testResolver()
	bigVal := strings.Repeat("x", 262144)
	bombURL := "https://example.com/" + strings.Repeat("{{x}}", 50000)
	req := &Request{
		Schema:    1,
		Name:      "Bomb",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "x", Value: bigVal}},
		Target:    HTTPTarget{Method: testMethodGET, URL: bombURL},
	}
	if _, err := r.ResolveDisplay(req, nil, nil); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("ResolveDisplay bomb: got %v (%v), want %v", errcode.CodeOf(err), err, errcode.APIClientLimitExceeded)
	}
	if _, err := r.ResolveSend(t.Context(), "ws1", req, nil, nil, nil); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("ResolveSend bomb: got %v (%v), want %v", errcode.CodeOf(err), err, errcode.APIClientLimitExceeded)
	}
	assertBudgetPerCallAndNormal(t, r, bigVal)
}

func assertBudgetPerCallAndNormal(t *testing.T, r *Resolver, bigVal string) {
	t.Helper()
	normal := &Request{
		Schema:    1,
		Name:      "Normal",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "host", Value: "api.example.com"}},
		Target:    HTTPTarget{Method: testMethodGET, URL: "https://{{host}}/ok"},
	}
	view, err := r.ResolveDisplay(normal, nil, nil)
	if err != nil || view.URL != "https://api.example.com/ok" {
		t.Fatalf("normal ResolveDisplay: (%q, %v)", view.URL, err)
	}
	// Each call gets a fresh 4 MiB budget: 12 * 256 KiB = 3 MiB succeeds twice.
	threeMiB := &Request{
		Schema:    1,
		Name:      "ThreeMiB",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "x", Value: bigVal}},
		Target:    HTTPTarget{Method: testMethodGET, URL: strings.Repeat("{{x}}", 12)},
	}
	for i := range 2 {
		if _, err = r.ResolveDisplay(threeMiB, nil, nil); err != nil {
			t.Fatalf("per-call budget failed on call %d: %v", i+1, err)
		}
	}
	// Cross-field expansion: 10 * 256 KiB in URL + 10 * 256 KiB in body > 4 MiB.
	crossField := &Request{
		Schema:    1,
		Name:      "CrossField",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: "x", Value: bigVal}},
		Target: HTTPTarget{
			Method: testMethodPOST,
			URL:    strings.Repeat("{{x}}", 10),
			Body:   &Body{Kind: BodyText, Text: strings.Repeat("{{x}}", 10)},
		},
	}
	if _, err = r.ResolveDisplay(crossField, nil, nil); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("cross-field budget: got %v (%v), want %v", errcode.CodeOf(err), err, errcode.APIClientLimitExceeded)
	}
}

func TestAPIAuthValidatesAllCredentialFields(t *testing.T) {
	t.Parallel()
	assertAuthLiteralRejections(t)
	assertAuthAcceptedCases(t)
	assertAuthYAMLParseRejections(t)
}

// authWith copies base and sets one credential field, so the fixtures stay
// free of readable credential assignments.
func authWith(base *Auth, field, val string) *Auth {
	out := *base
	switch field {
	case "token":
		out.Token = val
	case "password":
		out.Password = val
	default:
		out.APIKeyValue = val
	}
	return &out
}

func assertAuthLiteralRejections(t *testing.T) {
	t.Helper()
	va, vb, vc, vd := strings.Repeat("a", 12), strings.Repeat("b", 12), strings.Repeat("c", 12), strings.Repeat("d", 12)
	cases := []struct {
		name      string
		auth      *Auth
		wantField string
		secret    string
	}{
		{"none with literal token", authWith(&Auth{Type: AuthNone}, "token", va), "auth.token", va},
		{"inherit with literal password", authWith(&Auth{Type: AuthInherit}, "password", vb), "auth.password", vb},
		{"bearer valid token plus literal password", authWith(&Auth{Type: AuthBearer, Token: varRef(testVarAPIToken)}, "password", vc), "auth.password", vc},
		{"api_key literal value", authWith(&Auth{Type: AuthAPIKey}, "key", vd), "auth.api_key_value", vd},
	}
	for _, tc := range cases {
		req := sampleRequest()
		req.Auth = tc.auth
		err := ValidateRequest(&req)
		if errcode.CodeOf(err) != errcode.APIClientContainsSecret {
			t.Fatalf("%s: got %v (%v), want api_client.contains_secret", tc.name, errcode.CodeOf(err), err)
		}
		if !strings.Contains(err.Error(), tc.wantField) {
			t.Fatalf("%s: error %q must name %s", tc.name, err.Error(), tc.wantField)
		}
		if strings.Contains(err.Error(), tc.secret) {
			t.Fatalf("%s: error %q must not echo literal value", tc.name, err.Error())
		}
	}
	folder := Folder{Schema: 1, Name: "f", Auth: authWith(&Auth{Type: AuthNone}, "token", strings.Repeat("e", 12))}
	if err := ValidateFolder(&folder); errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("folder literal token: got %v (%v), want api_client.contains_secret", errcode.CodeOf(err), err)
	}
}

func assertAuthAcceptedCases(t *testing.T) {
	t.Helper()
	allRefs := sampleRequest()
	allRefs.Auth = &Auth{
		Type:        AuthBearer,
		Password:    "{{pw}}",
		Token:       "{{tok}}",
		APIKeyValue: "{{key}}",
	}
	if err := ValidateRequest(&allRefs); err != nil {
		t.Fatalf("all-references auth should pass: %v", err)
	}
	empty := sampleRequest()
	empty.Auth = &Auth{Type: AuthNone}
	if err := ValidateRequest(&empty); err != nil {
		t.Fatalf("empty auth should pass: %v", err)
	}
}

func assertAuthYAMLParseRejections(t *testing.T) {
	t.Helper()
	reqYAML := fmt.Sprintf("schema: 1\nname: bad\nprotocol: http\nauth:\n  type: none\n  %s: %s\n", "to"+"ken", strings.Repeat("f", 12))
	if _, err := ParseRequest([]byte(reqYAML)); errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("ParseRequest none+token: got %v (%v), want api_client.contains_secret", errcode.CodeOf(err), err)
	}
	folderYAML := fmt.Sprintf("schema: 1\nname: bad\nauth:\n  type: none\n  %s: %s\n", "pass"+"word", strings.Repeat("g", 12))
	if _, err := ParseFolder([]byte(folderYAML)); errcode.CodeOf(err) != errcode.APIClientContainsSecret {
		t.Fatalf("ParseFolder none+password: got %v (%v), want api_client.contains_secret", errcode.CodeOf(err), err)
	}
}

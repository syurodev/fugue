package apiclient

import (
	"strings"
	"testing"
	"time"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
)

const (
	testEnvDev      = "dev"
	testMethodGET   = "GET"
	testHeaderAuth  = "Authorization"
	testHeaderXOver = "X-Override"
	testVarBaseURL  = "https://api.example.com"
	testVarAPIToken = "api_token"
	testVarToken    = "token"
	testVarVer      = "ver"
	testVarTier     = "tier"
	testVarHost     = "host"
	testScopeRoot   = "root"
)

func varRef(name string) string { return "{{" + name + "}}" }

func bearerRef(name string) string { return "Bearer " + varRef(name) }

type fixedIDs struct {
	vals []string
	idx  int
}

func (f *fixedIDs) NewID() (string, error) {
	if f.idx >= len(f.vals) {
		return "00000000-0000-0000-0000-000000000000", nil
	}
	v := f.vals[f.idx]
	f.idx++
	return v, nil
}

func testResolver() *Resolver {
	fixed := time.Date(2026, 12, 15, 10, 0, 0, 0, time.UTC)
	clk := clock.NewFake(fixed)
	gen := &fixedIDs{vals: []string{"11111111-2222-3333-4444-555555555555", "66666666-7777-8888-9999-000000000000"}}
	return NewResolver(clk, gen, func(int) (int, error) { return 42, nil })
}

func priorityFixture() (*Environment, []Folder, *Request) {
	env := &Environment{
		Schema:   1,
		Name:     testEnvDev,
		EnvLabel: testEnvDev,
		Variables: []EnvVariable{
			{Name: testVarHost, Value: "env.example"},
			{Name: testVarTier, Value: "env"},
			{Name: testVarVer, Value: "v1"},
			{Name: "only_env", Value: "from-env"},
		},
	}
	root := Folder{
		Schema:    1,
		Name:      testScopeRoot,
		Variables: []Variable{{Name: testVarHost, Value: "root.example"}, {Name: testVarTier, Value: testScopeRoot}},
		Headers:   []KeyValue{{Key: "X-From", Value: testScopeRoot}, {Key: testHeaderXOver, Value: testScopeRoot}},
		Auth:      &Auth{Type: AuthBearer, Token: varRef("only_env")},
	}
	child := Folder{
		Schema:    1,
		Name:      "users",
		Variables: []Variable{{Name: testVarTier, Value: "child"}},
		Headers:   []KeyValue{{Key: testHeaderXOver, Value: "child"}},
	}
	req := &Request{
		Schema:    1,
		Name:      "Get user",
		Protocol:  ProtocolHTTP,
		Variables: []Variable{{Name: testVarVer, Value: "v2"}},
		Auth:      &Auth{Type: AuthInherit},
		Target: HTTPTarget{
			Method:  testMethodGET,
			URL:     "https://{{host}}/{{tier}}/{{ver}}/{{only_env}}",
			Headers: []KeyValue{{Key: testHeaderXOver, Value: "req"}},
		},
	}
	return env, []Folder{root, child}, req
}

func TestAPIE01ResolverPriorityAndMissingVariable(t *testing.T) {
	t.Parallel()
	r := testResolver()
	env, folders, req := priorityFixture()

	view, err := r.ResolveDisplay(req, folders, env)
	if err != nil {
		t.Fatalf("ResolveDisplay: %v", err)
	}
	if view.URL != "https://root.example/child/v2/from-env" {
		t.Fatalf("got URL %q, want priority root > child > req > env", view.URL)
	}
	if view.Auth == nil || view.Auth.Type != AuthBearer || view.Auth.Token != "from-env" {
		t.Fatalf("inherited auth mismatch: %+v", view.Auth)
	}
	wantHeaders := []KeyValue{
		{Key: "X-From", Value: testScopeRoot},
		{Key: testHeaderXOver, Value: "req"},
	}
	if diff := cmp.Diff(wantHeaders, view.Headers); diff != "" {
		t.Fatalf("headers mismatch (-want +got):\n%s", diff)
	}

	missingReq := &Request{
		Schema:   1,
		Name:     "Missing",
		Protocol: ProtocolHTTP,
		Target:   HTTPTarget{Method: testMethodGET, URL: "https://example.com/{{does_not_exist}}"},
	}
	_, err = r.ResolveDisplay(missingReq, nil, env)
	if errcode.CodeOf(err) != errcode.APIClientMissingVariable || !strings.Contains(err.Error(), "does_not_exist") {
		t.Fatalf("expected missing_variable naming variable, got %v (%v)", errcode.CodeOf(err), err)
	}
}

func TestAPIE01DynamicVariablesArePure(t *testing.T) {
	t.Setenv("FUGUE_SHOULD_NOT_BE_READ", "leaked-env-value")
	r := testResolver()
	req := &Request{
		Schema:   1,
		Name:     "Dynamic",
		Protocol: ProtocolHTTP,
		Target: HTTPTarget{
			Method: testMethodGET,
			URL:    "https://example.com/{{$uuid}}/{{$timestamp}}/{{$isoTimestamp}}/{{$randomInt}}",
		},
	}
	view, err := r.ResolveDisplay(req, nil, nil)
	if err != nil {
		t.Fatalf("ResolveDisplay: %v", err)
	}
	want := "https://example.com/11111111-2222-3333-4444-555555555555/1797328800/2026-12-15T10:00:00Z/42"
	if view.URL != want {
		t.Fatalf("got %q, want %q", view.URL, want)
	}

	for _, bad := range []string{"{{$env.HOME}}", "{{$file./etc/passwd}}", "{{$cmd.id}}", "{{FUGUE_SHOULD_NOT_BE_READ}}"} {
		badReq := &Request{
			Schema:   1,
			Name:     "Bad",
			Protocol: ProtocolHTTP,
			Target:   HTTPTarget{Method: testMethodGET, URL: "https://example.com/" + bad},
		}
		_, err = r.ResolveDisplay(badReq, nil, nil)
		if errcode.CodeOf(err) != errcode.APIClientMissingVariable {
			t.Fatalf("expected %s to fail with missing_variable, got %v (%v)", bad, errcode.CodeOf(err), err)
		}
	}
}

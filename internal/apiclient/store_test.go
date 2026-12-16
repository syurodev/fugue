package apiclient

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"sort"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

type memFiles struct {
	data map[string]string
}

func newMemFiles() *memFiles { return &memFiles{data: map[string]string{}} }

func hashContent(s string) string {
	sum := sha256.Sum256([]byte(s))
	return hex.EncodeToString(sum[:])
}

func (m *memFiles) ReadAPIFile(_ context.Context, _, _, relPath string) (*FileRead, error) {
	c, ok := m.data[relPath]
	if !ok {
		return nil, errcode.New(errcode.WorkspaceFileNotFound, "not found")
	}
	return &FileRead{Content: c, Stamp: FileStamp{Version: hashContent(c), Size: int64(len(c))}}, nil
}

func (m *memFiles) ListAPITree(_ context.Context, _, _ string, maxEntries int) (TreeListing, error) {
	var out []string
	for k := range m.data {
		if len(out) >= maxEntries {
			return TreeListing{}, errcode.New(errcode.WorkspaceFileTooLarge, "too many files")
		}
		out = append(out, k)
	}
	sort.Strings(out)
	return TreeListing{Files: out}, nil
}

func (m *memFiles) WriteAPIFile(_ context.Context, _, _, relPath, baseVersion, content string) (FileStamp, error) {
	if existing, ok := m.data[relPath]; ok {
		if cur := hashContent(existing); cur != baseVersion {
			return FileStamp{}, errcode.New(errcode.WorkspaceFileChanged, "conflict")
		}
	} else if baseVersion != "" {
		return FileStamp{}, errcode.New(errcode.WorkspaceFileNotFound, "not found")
	}
	m.data[relPath] = content
	return FileStamp{Version: hashContent(content), Size: int64(len(content))}, nil
}

func (m *memFiles) DeleteAPIFile(_ context.Context, _, _, relPath, baseVersion string) error {
	existing, ok := m.data[relPath]
	if !ok {
		return errcode.New(errcode.WorkspaceFileNotFound, "not found")
	}
	if baseVersion != "" && hashContent(existing) != baseVersion {
		return errcode.New(errcode.WorkspaceFileChanged, "conflict")
	}
	delete(m.data, relPath)
	return nil
}

func (m *memFiles) MoveAPIFile(_ context.Context, _, _, from, to, baseVersion string) (FileStamp, error) {
	existing, ok := m.data[from]
	if !ok {
		return FileStamp{}, errcode.New(errcode.WorkspaceFileNotFound, "not found")
	}
	if baseVersion != "" && hashContent(existing) != baseVersion {
		return FileStamp{}, errcode.New(errcode.WorkspaceFileChanged, "conflict")
	}
	if _, exists := m.data[to]; exists {
		return FileStamp{}, errcode.New(errcode.WorkspaceFileExists, "exists")
	}
	delete(m.data, from)
	m.data[to] = existing
	return FileStamp{Version: hashContent(existing), Size: int64(len(existing))}, nil
}

func sampleRequest() Request {
	enabledTrue := true
	verifyFalse := false
	return Request{
		Schema:      1,
		ID:          "11111111-2222-3333-4444-555555555555",
		Name:        "Create user",
		Description: "Creates a user",
		Protocol:    ProtocolHTTP,
		Target: HTTPTarget{
			Method:   "POST",
			URL:      testVarBaseURL + "/users",
			Query:    []KeyValue{{Key: "dry", Value: "1", Enabled: &enabledTrue}},
			Headers:  []KeyValue{{Key: "Content-Type", Value: "application/json"}, {Key: testHeaderAuth, Value: bearerRef(testVarToken)}},
			Body:     &Body{Kind: BodyJSON, Text: `{"name":"alice"}`},
			Settings: &HTTPSettings{TimeoutSeconds: 15, FollowRedirects: &enabledTrue, VerifyTLS: &verifyFalse},
		},
		Auth:      &Auth{Type: AuthBearer, Token: varRef(testVarToken)},
		Extract:   []ExtractRule{{Name: "uid", Source: "body", Expression: "$.id", Secret: false}},
		Assert:    []AssertRule{{Source: "status", Operator: "eq", Expected: "201"}},
		Variables: []Variable{{Name: testVarVer, Value: "v1"}},
	}
}

func TestAPIE02YAMLRoundTripAndFileRules(t *testing.T) {
	t.Parallel()
	req := sampleRequest()
	assertYAMLRoundTrip(t, &req)
	assertYAMLRejections(t)
	assertServiceFileRules(t, &req)
}

func assertYAMLRoundTrip(t *testing.T, req *Request) {
	t.Helper()
	raw, err := MarshalRequest(req)
	if err != nil {
		t.Fatalf("MarshalRequest: %v", err)
	}
	gotReq, err := ParseRequest(raw)
	if err != nil {
		t.Fatalf("ParseRequest: %v", err)
	}
	if diff := cmp.Diff(*req, gotReq); diff != "" {
		t.Fatalf("request round-trip mismatch (-want +got):\n%s", diff)
	}
	warn := true
	env := Environment{
		Schema:               1,
		Name:                 "Staging",
		EnvLabel:             "stg",
		Origins:              []string{testVarBaseURL, "https://auth.example.com:8443"},
		WarnBeforeProdWrites: &warn,
		Color:                "#22aa55",
		Variables: []EnvVariable{
			{Name: "base_url", Value: testVarBaseURL},
			{Name: testVarToken, Secret: true, SecretRef: testVarAPIToken, SecretScope: "workspace"},
		},
	}
	envRaw, err := MarshalEnvironment(&env)
	if err != nil {
		t.Fatalf("MarshalEnvironment: %v", err)
	}
	gotEnv, err := ParseEnvironment(envRaw)
	if err != nil {
		t.Fatalf("ParseEnvironment: %v", err)
	}
	if diff := cmp.Diff(env, gotEnv); diff != "" {
		t.Fatalf("environment round-trip mismatch (-want +got):\n%s", diff)
	}
}

func assertYAMLRejections(t *testing.T) {
	t.Helper()
	if _, err := ParseRequest([]byte("schema: 1\nname: ws\nprotocol: websocket\n")); errcode.CodeOf(err) != errcode.APIClientUnsupportedProtocol {
		t.Fatalf("expected unsupported_protocol, got %v (%v)", errcode.CodeOf(err), err)
	}
	if _, err := ParseRequest([]byte("schema: 99\nname: future\nprotocol: http\n")); errcode.CodeOf(err) != errcode.APIClientUnsupportedSchema {
		t.Fatalf("expected unsupported_schema, got %v (%v)", errcode.CodeOf(err), err)
	}
	_, err := ParseEnvironment([]byte("schema: 1\nname: dev\nenv_label: dev\norgins:\n  - https://example.com\n"))
	if errcode.CodeOf(err) != errcode.APIClientUnknownField {
		t.Fatalf("expected unknown_field, got %v (%v)", errcode.CodeOf(err), err)
	}
	var pe *ParseError
	if !errors.As(err, &pe) || pe.Line() != 4 || !strings.Contains(err.Error(), "orgins") {
		t.Fatalf("expected error naming orgins at line 4, got %v", err)
	}
}

func assertServiceFileRules(t *testing.T, req *Request) {
	t.Helper()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	saved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path:    ".fugue/api/users/create.request.yaml",
		Request: *req,
	})
	if err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	files.data[saved.Path] += "\n# hand edit\n"
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path: saved.Path, BaseVersion: saved.Stamp.Version, Request: *req,
	}); errcode.CodeOf(err) != errcode.APIClientConflict {
		t.Fatalf("expected conflict on stale stamp, got %v (%v)", errcode.CodeOf(err), err)
	}
	cur, err := svc.GetRequest(t.Context(), "ws1", "", saved.Path)
	if err != nil {
		t.Fatalf("GetRequest: %v", err)
	}
	moved, err := svc.MoveRequest(t.Context(), "ws1", "", saved.Path, ".fugue/api/archive/create-v2.request.yaml", cur.Stamp.Version)
	if err != nil || moved.Request.ID != req.ID {
		t.Fatalf("MoveRequest id mismatch: (%v, %v)", moved.Request.ID, err)
	}
	assertBrokenAndDuplicateAndSideBody(t, svc, files, req, moved.Path)
}

func assertBrokenAndDuplicateAndSideBody(t *testing.T, svc *Service, files *memFiles, req *Request, movedPath string) {
	t.Helper()
	files.data[".fugue/api/copy.request.yaml"] = files.data[movedPath]
	files.data[".fugue/api/broken.request.yaml"] = "schema: 1\nname: [unterminated\n"
	listing, err := svc.ListCollections(t.Context(), "ws1", "")
	if err != nil {
		t.Fatalf("ListCollections: %v", err)
	}
	if len(listing.Requests) != 2 || len(listing.BrokenFiles) != 1 || len(listing.DuplicateIDs) != 1 {
		t.Fatalf("unexpected listing: reqs=%d broken=%+v dup=%+v", len(listing.Requests), listing.BrokenFiles, listing.DuplicateIDs)
	}
	bigBody := strings.Repeat("a", SideBodyThresholdBytes+10)
	bigReq := *req
	bigReq.ID = "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"
	bigReq.Target = HTTPTarget{Method: "POST", URL: testVarBaseURL + "/big", Body: &Body{Kind: BodyJSON, Text: bigBody}}
	bigSaved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path: ".fugue/api/big.request.yaml", Request: bigReq,
	})
	if err != nil {
		t.Fatalf("SaveRequest big: %v", err)
	}
	if _, ok := files.data[".fugue/api/big.body.json"]; !ok {
		t.Fatalf("expected side body file .fugue/api/big.body.json")
	}
	bigLoaded, err := svc.GetRequest(t.Context(), "ws1", "", bigSaved.Path)
	if err != nil {
		t.Fatalf("GetRequest big: %v", err)
	}
	ht, ok := bigLoaded.Request.Target.(HTTPTarget)
	if !ok || ht.Body == nil || ht.Body.Text != bigBody {
		t.Fatalf("side body file content did not round-trip")
	}
}

func TestAPIE02OriginsValidation(t *testing.T) {
	t.Parallel()
	if err := ValidateOrigins([]string{testVarBaseURL, "http://localhost:8080"}); err != nil {
		t.Fatalf("valid origins rejected: %v", err)
	}
	for _, bad := range []string{
		"ftp://example.com",
		"https://example.com/path",
		"https://example.com/",
		"https://example.com?a=1",
		"https://user:pass@example.com",
		"not-a-url",
	} {
		if err := ValidateOrigins([]string{bad}); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("expected invalid origin for %q, got %v (%v)", bad, errcode.CodeOf(err), err)
		}
	}
	tooMany := make([]string, MaxOrigins+1)
	for i := range tooMany {
		tooMany[i] = fmt.Sprintf("https://s%d.example.com", i)
	}
	if err := ValidateOrigins(tooMany); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("expected limit_exceeded for %d origins, got %v", len(tooMany), errcode.CodeOf(err))
	}
}

func TestAPIE02LimitsAndAliasBomb(t *testing.T) {
	t.Parallel()
	bomb := `schema: 1
name: bomb
protocol: http
a: &a ["x", "x", "x", "x", "x", "x", "x", "x", "x", "x"]
b: &b [*a, *a, *a, *a, *a, *a, *a, *a, *a, *a]
c: &c [*b, *b, *b, *b, *b, *b, *b, *b, *b, *b]
d: &d [*c, *c, *c, *c, *c, *c, *c, *c, *c, *c]
e: &e [*d, *d, *d, *d, *d, *d, *d, *d, *d, *d]
`
	if _, err := ParseRequest([]byte(bomb)); errcode.CodeOf(err) != errcode.APIClientAliasBomb {
		t.Fatalf("expected alias_bomb, got %v (%v)", errcode.CodeOf(err), err)
	}
	oversized := make([]byte, MaxFileBytes+1)
	if _, err := ParseRequest(oversized); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("expected limit_exceeded for oversized file, got %v (%v)", errcode.CodeOf(err), err)
	}
	files := newMemFiles()
	for i := range MaxRequestsPerCollection + 1 {
		files.data[fmt.Sprintf(".fugue/api/r%04d.request.yaml", i)] = "schema: 1\nname: r\nprotocol: http\n"
	}
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	if _, err := svc.ListCollections(t.Context(), "ws1", ""); errcode.CodeOf(err) != errcode.APIClientLimitExceeded {
		t.Fatalf("expected limit_exceeded for >5000 requests, got %v (%v)", errcode.CodeOf(err), err)
	}
}

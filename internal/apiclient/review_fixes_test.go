package apiclient

import (
	"context"
	"errors"
	"strings"
	"testing"
	"time"

	"github.com/syurodev/fugue/internal/platform/clock"
	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/platform/ids"
)

type memActiveEnv struct {
	values map[string]string
}

func newMemActiveEnv() *memActiveEnv { return &memActiveEnv{values: map[string]string{}} }

func (m *memActiveEnv) GetActiveEnvironment(_ context.Context, workspaceID string) (string, error) {
	return m.values[workspaceID], nil
}

func (m *memActiveEnv) SetActiveEnvironment(_ context.Context, workspaceID, envName string) error {
	m.values[workspaceID] = envName
	return nil
}

func (m *memActiveEnv) ClearActiveEnvironmentIf(_ context.Context, workspaceID, expected string) error {
	if m.values[workspaceID] == expected {
		delete(m.values, workspaceID)
	}
	return nil
}

type failSideMoveFiles struct {
	*memFiles
	failFrom string
}

func (f *failSideMoveFiles) MoveAPIFile(ctx context.Context, wsID, root, from, to, base string) (FileStamp, error) {
	if from == f.failFrom {
		return FileStamp{}, errcode.New(errcode.Internal, "simulated side move failure")
	}
	return f.memFiles.MoveAPIFile(ctx, wsID, root, from, to, base)
}

type failingRandom struct{ err error }

func (f failingRandom) Read([]byte) error { return f.err }

var errRandomBoom = errors.New("entropy unavailable")

const testMethodPOST = "POST"

func mustHTTPTarget(t *testing.T, req *Request) HTTPTarget {
	t.Helper()
	ht, ok := req.Target.(HTTPTarget)
	if !ok {
		t.Fatalf("expected HTTPTarget, got %T", req.Target)
	}
	return ht
}

func TestAPISaveRequestStaleBaseVersionKeepsSideFile(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	reqPath := ".fugue/api/big.request.yaml"
	sidePath := ".fugue/api/big.body.json"
	original := strings.Repeat("a", SideBodyThresholdBytes+32)
	req := sampleRequest()
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/big", Body: &Body{Kind: BodyJSON, Text: original}}
	saved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: reqPath, Request: req})
	if err != nil {
		t.Fatalf("SaveRequest initial: %v", err)
	}
	// Simulate an out-of-band edit to the request file so saved.Stamp.Version is stale.
	files.data[reqPath] += "\n# external change\n"
	updated := strings.Repeat("b", SideBodyThresholdBytes+64)
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/big", Body: &Body{Kind: BodyJSON, Text: updated}}
	_, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path:        reqPath,
		BaseVersion: saved.Stamp.Version,
		Request:     req,
	})
	if errcode.CodeOf(err) != errcode.APIClientConflict {
		t.Fatalf("expected conflict, got %v (%v)", errcode.CodeOf(err), err)
	}
	if files.data[sidePath] != original {
		t.Fatalf("side file was modified on stale BaseVersion conflict")
	}
}

func TestAPISaveRequestShrinkBodyAndChangeKind(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	reqPath := ".fugue/api/payload.request.yaml"
	xmlSaved := assertKindChangeReplacesSideFile(t, svc, files, reqPath)
	assertShrinkRemovesSideFile(t, svc, files, reqPath, xmlSaved.Stamp.Version)
}

func assertKindChangeReplacesSideFile(t *testing.T, svc *Service, files *memFiles, reqPath string) RequestRecord {
	t.Helper()
	jsonSide := ".fugue/api/payload.body.json"
	xmlSide := ".fugue/api/payload.body.xml"
	bigJSON := strings.Repeat("j", SideBodyThresholdBytes+10)
	req := sampleRequest()
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/p", Body: &Body{Kind: BodyJSON, Text: bigJSON}}
	if _, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: reqPath, Request: req}); err != nil {
		t.Fatalf("SaveRequest big json: %v", err)
	}
	loaded, err := svc.GetRequest(t.Context(), "ws1", "", reqPath)
	if err != nil {
		t.Fatalf("GetRequest big json: %v", err)
	}
	bigXML := strings.Repeat("x", SideBodyThresholdBytes+10)
	xmlReq := loaded.Request
	ht := mustHTTPTarget(t, &xmlReq)
	bodyCopy := *ht.Body
	bodyCopy.Kind = BodyXML
	bodyCopy.Text = bigXML
	ht.Body = &bodyCopy
	xmlReq.Target = ht
	xmlSaved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path: reqPath, BaseVersion: loaded.Stamp.Version, Request: xmlReq,
	})
	if err != nil {
		t.Fatalf("SaveRequest big xml: %v", err)
	}
	if _, exists := files.data[jsonSide]; exists {
		t.Fatalf("expected old side file %s to be deleted after kind change", jsonSide)
	}
	if files.data[xmlSide] != bigXML {
		t.Fatalf("expected new side file %s to contain xml body", xmlSide)
	}
	return xmlSaved
}

func assertShrinkRemovesSideFile(t *testing.T, svc *Service, files *memFiles, reqPath, baseVersion string) {
	t.Helper()
	xmlSide := ".fugue/api/payload.body.xml"
	xmlLoaded, err := svc.GetRequest(t.Context(), "ws1", "", reqPath)
	if err != nil {
		t.Fatalf("GetRequest big xml: %v", err)
	}
	smallReq := xmlLoaded.Request
	sht := mustHTTPTarget(t, &smallReq)
	sbody := *sht.Body
	sbody.Text = "<ok/>"
	sht.Body = &sbody
	smallReq.Target = sht
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{
		Path: reqPath, BaseVersion: baseVersion, Request: smallReq,
	}); err != nil {
		t.Fatalf("SaveRequest small inline: %v", err)
	}
	if _, exists := files.data[xmlSide]; exists {
		t.Fatalf("expected side file %s to be deleted after shrinking body", xmlSide)
	}
	after, err := svc.GetRequest(t.Context(), "ws1", "", reqPath)
	if err != nil {
		t.Fatalf("GetRequest after shrink: %v", err)
	}
	gotHT := mustHTTPTarget(t, &after.Request)
	if gotHT.Body == nil || gotHT.Body.Text != "<ok/>" || gotHT.Body.BodyFile != "" {
		t.Fatalf("unexpected body after shrink: %+v", gotHT.Body)
	}
}

func TestAPIMoveRequestAtomicAndPreParse(t *testing.T) {
	t.Parallel()
	t.Run("broken request is not moved", assertBrokenRequestNotMoved)
	t.Run("side move failure rolls back request move", assertSideMoveRollback)
}

func assertBrokenRequestNotMoved(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	from := ".fugue/api/broken.request.yaml"
	to := ".fugue/api/moved/broken.request.yaml"
	files.data[from] = "schema: 1\nname: [unterminated\n"
	if _, err = svc.MoveRequest(t.Context(), "ws1", "", from, to, ""); err == nil {
		t.Fatalf("expected parse error")
	}
	if _, ok := files.data[from]; !ok {
		t.Fatalf("broken request must remain at source path")
	}
	if _, ok := files.data[to]; ok {
		t.Fatalf("broken request must not be moved to destination")
	}
}

func assertSideMoveRollback(t *testing.T) {
	t.Parallel()
	base := newMemFiles()
	from := ".fugue/api/src/large.request.yaml"
	to := ".fugue/api/dst/large.request.yaml"
	sideFrom := ".fugue/api/src/large.body.json"
	sideTo := ".fugue/api/dst/large.body.json"
	failing := &failSideMoveFiles{memFiles: base, failFrom: sideFrom}
	svc, err := New(&Options{Files: failing})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	req := sampleRequest()
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/l", Body: &Body{Kind: BodyJSON, Text: strings.Repeat("z", SideBodyThresholdBytes+5)}}
	saved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: from, Request: req})
	if err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	if _, err = svc.MoveRequest(t.Context(), "ws1", "", from, to, saved.Stamp.Version); err == nil {
		t.Fatalf("expected side move failure")
	}
	if _, ok := base.data[from]; !ok {
		t.Fatalf("request move should have been rolled back to %s", from)
	}
	if _, ok := base.data[to]; ok {
		t.Fatalf("destination %s should not exist after rollback", to)
	}
	if _, ok := base.data[sideFrom]; !ok {
		t.Fatalf("side file %s should remain", sideFrom)
	}
	if _, ok := base.data[sideTo]; ok {
		t.Fatalf("side destination %s should not exist", sideTo)
	}
}

func TestAPIDeleteEnvironmentClearsActiveAndPreviewIgnoresMissingActive(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	active := newMemActiveEnv()
	svc, err := New(&Options{Files: files, ActiveEnv: active})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	reqPath := ".fugue/api/ping.request.yaml"
	req := sampleRequest()
	req.Auth = nil
	req.Target = HTTPTarget{Method: testMethodGET, URL: "https://example.com/ping"}
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: reqPath, Request: req}); err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	envRec, err := svc.SaveEnvironment(t.Context(), "ws1", "", "staging", "", &Environment{
		Schema: 1, Name: "Staging", EnvLabel: "stg",
	})
	if err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	if err = svc.SetActiveEnvironment(t.Context(), "ws1", "staging"); err != nil {
		t.Fatalf("SetActiveEnvironment: %v", err)
	}
	if err = svc.DeleteEnvironment(t.Context(), "ws1", "", "staging", envRec.Stamp.Version); err != nil {
		t.Fatalf("DeleteEnvironment: %v", err)
	}
	gotActive, err := svc.GetActiveEnvironment(t.Context(), "ws1")
	if err != nil || gotActive != "" {
		t.Fatalf("expected active env cleared after delete, got %q (%v)", gotActive, err)
	}
	// Simulate an active env whose file disappeared externally.
	active.values["ws1"] = "ghost"
	view, err := svc.PreviewRequest(t.Context(), "ws1", "", reqPath, "")
	if err != nil {
		t.Fatalf("expected PreviewRequest with missing active env to succeed, got %v", err)
	}
	if view.URL != "https://example.com/ping" {
		t.Fatalf("unexpected preview URL: %q", view.URL)
	}
	// Explicit missing envName must still fail with APIClientNotFound.
	if _, err = svc.PreviewRequest(t.Context(), "ws1", "", reqPath, "ghost"); errcode.CodeOf(err) != errcode.APIClientNotFound {
		t.Fatalf("expected not_found for explicit missing env, got %v (%v)", errcode.CodeOf(err), err)
	}
}

func TestAPIRequestPathValidation(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	req := sampleRequest()
	badPaths := []string{
		".fugue/api/foo.yaml",
		".fugue/api/collection.yaml",
		".fugue/api/users/collection.yaml",
		".fugue/api/environments/dev.request.yaml",
		".fugue/api/environments/dev.yaml",
		".fugue/api/.request.yaml",
		"outside/foo.request.yaml",
		".fugue/api/../foo.request.yaml",
	}
	validPath := ".fugue/api/ok.request.yaml"
	for _, p := range badPaths {
		if _, err = svc.GetRequest(t.Context(), "ws1", "", p); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("GetRequest(%q): got %v, want %v", p, errcode.CodeOf(err), errcode.APIClientInvalid)
		}
		if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: p, Request: req}); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("SaveRequest(%q): got %v, want %v", p, errcode.CodeOf(err), errcode.APIClientInvalid)
		}
		if err = svc.DeleteRequest(t.Context(), "ws1", "", p, ""); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("DeleteRequest(%q): got %v, want %v", p, errcode.CodeOf(err), errcode.APIClientInvalid)
		}
		if _, err = svc.MoveRequest(t.Context(), "ws1", "", p, validPath, ""); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("MoveRequest(from=%q): got %v, want %v", p, errcode.CodeOf(err), errcode.APIClientInvalid)
		}
		if _, err = svc.MoveRequest(t.Context(), "ws1", "", validPath, p, ""); errcode.CodeOf(err) != errcode.APIClientInvalid {
			t.Fatalf("MoveRequest(to=%q): got %v, want %v", p, errcode.CodeOf(err), errcode.APIClientInvalid)
		}
	}
}

func TestAPIPreviewRequestFailsOnBrokenCollectionYAML(t *testing.T) {
	t.Parallel()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	reqPath := ".fugue/api/users/get.request.yaml"
	req := sampleRequest()
	req.Auth = nil
	req.Target = HTTPTarget{Method: testMethodGET, URL: "https://example.com/users"}
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: reqPath, Request: req}); err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	secretMarker := "SECRET_COLLECTION_CONTENT_DO_NOT_ECHO"
	colPath := ".fugue/api/collection.yaml"
	files.data[colPath] = "schema: 1\nname: [unterminated " + secretMarker + "\n"
	_, err = svc.PreviewRequest(t.Context(), "ws1", "", reqPath, "")
	if err == nil {
		t.Fatalf("expected PreviewRequest to fail on broken collection.yaml")
	}
	if !strings.Contains(err.Error(), colPath) {
		t.Fatalf("expected error to name %s, got %q", colPath, err.Error())
	}
	if strings.Contains(err.Error(), secretMarker) {
		t.Fatalf("error message must not echo file content: %q", err.Error())
	}
	if errcode.CodeOf(err) == "" || errcode.CodeOf(err) == errcode.Internal {
		t.Fatalf("expected typed api client error code, got %v", errcode.CodeOf(err))
	}
}

func TestAPIRandomIntPortErrorAndDeterminism(t *testing.T) {
	t.Parallel()
	clk := clock.NewFake(time.Date(2026, 12, 15, 10, 0, 0, 0, time.UTC))
	req := &Request{
		Schema:   1,
		Name:     "Rand",
		Protocol: ProtocolHTTP,
		Target:   HTTPTarget{Method: testMethodGET, URL: "https://example.com/{{$randomInt}}"},
	}
	r1 := NewResolver(clk, nil, randomIntFromPort(ids.NewDeterministic("seed-a")))
	r2 := NewResolver(clk, nil, randomIntFromPort(ids.NewDeterministic("seed-a")))
	v1, err := r1.ResolveDisplay(req, nil, nil)
	if err != nil {
		t.Fatalf("r1 ResolveDisplay: %v", err)
	}
	v2, err := r2.ResolveDisplay(req, nil, nil)
	if err != nil {
		t.Fatalf("r2 ResolveDisplay: %v", err)
	}
	if v1.URL != v2.URL {
		t.Fatalf("expected deterministic $randomInt URL, got %q vs %q", v1.URL, v2.URL)
	}
	rFail := NewResolver(clk, nil, randomIntFromPort(failingRandom{err: errRandomBoom}))
	if _, err = rFail.ResolveDisplay(req, nil, nil); err == nil {
		t.Fatalf("expected error when random port fails")
	}
}

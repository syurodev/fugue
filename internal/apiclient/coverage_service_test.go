package apiclient

import (
	"context"
	"fmt"
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

type failReadFiles struct {
	*memFiles
	failPath string
	failErr  error
}

func (f *failReadFiles) ReadAPIFile(ctx context.Context, wsID, root, rel string) (*FileRead, error) {
	if rel == f.failPath {
		return nil, f.failErr
	}
	return f.memFiles.ReadAPIFile(ctx, wsID, root, rel)
}

func TestAPIServiceCollectionsDeleteAndEnvironments(t *testing.T) {
	t.Parallel()
	assertListCollectionsWithFolders(t)
	assertDeleteRequestWithSideBody(t)
	assertEnvironmentsLifecycle(t)
	assertServiceErrorPaths(t)
}

func assertListCollectionsWithFolders(t *testing.T) {
	t.Helper()
	colPath := APIRootDir + "/" + CollectionFileName
	badColPath := ".fugue/api/bad/collection.yaml"
	errColPath := ".fugue/api/err/collection.yaml"
	files := &failReadFiles{
		memFiles: newMemFiles(),
		failPath: errColPath,
		failErr:  errcode.New(errcode.Internal, "simulated read error"),
	}
	files.data[colPath] = "schema: 1\nname: Root\nvariables:\n  - name: base\n    value: https://example.com\n"
	files.data[badColPath] = "schema: 1\nname: [broken\n"
	files.data[errColPath] = "schema: 1\nname: Unreadable\n"
	files.data[".fugue/api/notes.txt"] = "ignored"
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	getReq := Request{
		Schema:   1,
		ID:       "22222222-3333-4444-5555-666666666666",
		Name:     "Get",
		Protocol: ProtocolHTTP,
		Target:   HTTPTarget{Method: testMethodGET, URL: "{{base}}/users"},
	}
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: ".fugue/api/users/get.request.yaml", Request: getReq}); err != nil {
		t.Fatalf("SaveRequest get: %v", err)
	}
	listing, err := svc.ListCollections(t.Context(), "ws1", "")
	if err != nil {
		t.Fatalf("ListCollections: %v", err)
	}
	if len(listing.Folders) != 1 || listing.Folders[0].Folder.Name != "Root" {
		t.Fatalf("expected 1 valid folder, got %+v", listing.Folders)
	}
	if len(listing.BrokenFiles) != 2 {
		t.Fatalf("expected 2 broken folder files, got %+v", listing.BrokenFiles)
	}
	view, err := svc.PreviewRequest(t.Context(), "ws1", "", ".fugue/api/users/get.request.yaml", "")
	if err != nil || view.URL != "https://example.com/users" {
		t.Fatalf("PreviewRequest with folder chain: (%q, %v)", view.URL, err)
	}
}

func assertDeleteRequestWithSideBody(t *testing.T) {
	t.Helper()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	reqPath := ".fugue/api/del.request.yaml"
	sidePath := ".fugue/api/del.body.json"
	req := sampleRequest()
	req.Target = HTTPTarget{Method: testMethodPOST, URL: testVarBaseURL + "/del", Body: &Body{Kind: BodyJSON, Text: strings.Repeat("d", SideBodyThresholdBytes+10)}}
	saved, err := svc.SaveRequest(t.Context(), "ws1", "", &SaveRequestInput{Path: reqPath, Request: req})
	if err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	if err = svc.DeleteRequest(t.Context(), "ws1", "", ".fugue/api/missing.request.yaml", ""); errcode.CodeOf(err) != errcode.APIClientNotFound {
		t.Fatalf("DeleteRequest missing: got %v, want not_found", errcode.CodeOf(err))
	}
	if err = svc.DeleteRequest(t.Context(), "ws1", "", reqPath, "stale"); errcode.CodeOf(err) != errcode.APIClientConflict {
		t.Fatalf("DeleteRequest stale: got %v, want conflict", errcode.CodeOf(err))
	}
	if err = svc.DeleteRequest(t.Context(), "ws1", "", reqPath, saved.Stamp.Version); err != nil {
		t.Fatalf("DeleteRequest: %v", err)
	}
	if _, ok := files.data[reqPath]; ok {
		t.Fatalf("request file still exists after delete")
	}
	if _, ok := files.data[sidePath]; ok {
		t.Fatalf("side body file still exists after delete")
	}
}

func assertEnvironmentsLifecycle(t *testing.T) {
	t.Helper()
	errEnvPath := EnvironmentsDir + "/err.yaml"
	files := &failReadFiles{
		memFiles: newMemFiles(),
		failPath: errEnvPath,
		failErr:  errcode.New(errcode.Internal, "simulated read error"),
	}
	files.data[errEnvPath] = "schema: 1\nname: Err\nenv_label: err\n"
	files.data[EnvironmentsDir+"/broken.yaml"] = "schema: 1\nname: [broken\n"
	files.data[EnvironmentsDir+"/readme.txt"] = "ignored"
	active := newMemActiveEnv()
	svc, err := New(&Options{Files: files, ActiveEnv: active})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	envName := "loc"
	env := &Environment{Name: "Local", EnvLabel: envName, Variables: []EnvVariable{{Name: "host", Value: "localhost"}}}
	saved, err := svc.SaveEnvironment(t.Context(), "ws1", "", envName, "", env)
	if err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	if saved.Environment.Schema != CurrentSchemaVersion {
		t.Fatalf("expected default schema %d, got %d", CurrentSchemaVersion, saved.Environment.Schema)
	}
	listing, err := svc.ListEnvironments(t.Context(), "ws1", "")
	if err != nil {
		t.Fatalf("ListEnvironments: %v", err)
	}
	if len(listing.Environments) != 1 || len(listing.BrokenFiles) != 2 {
		t.Fatalf("unexpected env listing: envs=%d broken=%+v", len(listing.Environments), listing.BrokenFiles)
	}
	assertActiveAndDeleteOther(t, svc, envName)
}

func assertActiveAndDeleteOther(t *testing.T, svc *Service, envName string) {
	t.Helper()
	if err := svc.SetActiveEnvironment(t.Context(), "ws1", "../invalid"); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("SetActiveEnvironment invalid: got %v, want invalid", errcode.CodeOf(err))
	}
	if err := svc.SetActiveEnvironment(t.Context(), "ws1", envName); err != nil {
		t.Fatalf("SetActiveEnvironment: %v", err)
	}
	got, err := svc.GetActiveEnvironment(t.Context(), "ws1")
	if err != nil || got != envName {
		t.Fatalf("GetActiveEnvironment = (%q, %v)", got, err)
	}
	other, err := svc.SaveEnvironment(t.Context(), "ws1", "", "other", "", &Environment{Name: "Other", EnvLabel: "other"})
	if err != nil {
		t.Fatalf("SaveEnvironment other: %v", err)
	}
	if err = svc.DeleteEnvironment(t.Context(), "ws1", "", "other", other.Stamp.Version); err != nil {
		t.Fatalf("DeleteEnvironment other: %v", err)
	}
	if got, err = svc.GetActiveEnvironment(t.Context(), "ws1"); err != nil || got != envName {
		t.Fatalf("active env should remain %s, got (%q, %v)", envName, got, err)
	}
}

func assertServiceErrorPaths(t *testing.T) {
	t.Helper()
	files := newMemFiles()
	svc, err := New(&Options{Files: files})
	if err != nil {
		t.Fatalf("New: %v", err)
	}
	if _, err = svc.SaveRequest(t.Context(), "ws1", "", nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("SaveRequest(nil): got %v, want invalid", errcode.CodeOf(err))
	}
	if err = svc.SetActiveEnvironment(t.Context(), "ws1", "dev"); errcode.CodeOf(err) != errcode.Unavailable {
		t.Fatalf("SetActiveEnvironment without store: got %v", errcode.CodeOf(err))
	}
	if _, err = svc.GetActiveEnvironment(t.Context(), "ws1"); errcode.CodeOf(err) != errcode.Unavailable {
		t.Fatalf("GetActiveEnvironment without store: got %v", errcode.CodeOf(err))
	}
	if errcode.CodeOf(mapFileErr("op", errcode.New(errcode.WorkspaceFileExists, "exists"))) != errcode.APIClientConflict {
		t.Fatalf("expected WorkspaceFileExists -> APIClientConflict")
	}
	if errcode.CodeOf(mapFileErr("op", errcode.New(errcode.WorkspaceFileTooLarge, "big"))) != errcode.APIClientLimitExceeded {
		t.Fatalf("expected WorkspaceFileTooLarge -> APIClientLimitExceeded")
	}
}

func TestAPIValidationAndYAMLEdgeCases(t *testing.T) {
	t.Parallel()
	assertFolderAndEnvYAMLRoundTrip(t)
	assertValidatorRefusals(t)
}

func assertFolderAndEnvYAMLRoundTrip(t *testing.T) {
	t.Helper()
	folder := Folder{
		Schema:    1,
		Name:      "Users",
		Auth:      &Auth{Type: AuthInherit},
		Headers:   []KeyValue{{Key: "X-App", Value: "fugue"}},
		Variables: []Variable{{Name: "ver", Value: "v1"}},
	}
	raw, err := marshalYAML(&folder)
	if err != nil {
		t.Fatalf("marshalYAML folder: %v", err)
	}
	got, err := ParseFolder(raw)
	if err != nil {
		t.Fatalf("ParseFolder: %v", err)
	}
	if diff := cmp.Diff(folder, got); diff != "" {
		t.Fatalf("folder round-trip mismatch:\n%s", diff)
	}
	if _, err = ParseFolder([]byte("schema: 99\nname: future\n")); errcode.CodeOf(err) != errcode.APIClientUnsupportedSchema {
		t.Fatalf("ParseFolder unsupported schema: got %v", errcode.CodeOf(err))
	}
	if _, err = ParseFolder([]byte("schema: 1\nname: bad\nunknown_field: 1\n")); errcode.CodeOf(err) != errcode.APIClientUnknownField {
		t.Fatalf("ParseFolder unknown field: got %v", errcode.CodeOf(err))
	}
	if _, err = ParseEnvironment([]byte("schema: 99\nname: future\nenv_label: dev\n")); errcode.CodeOf(err) != errcode.APIClientUnsupportedSchema {
		t.Fatalf("ParseEnvironment unsupported schema: got %v", errcode.CodeOf(err))
	}
	if _, err = MarshalRequest(nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("MarshalRequest(nil): got %v", errcode.CodeOf(err))
	}
	if _, err = MarshalEnvironment(nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("MarshalEnvironment(nil): got %v", errcode.CodeOf(err))
	}
}

func assertValidatorRefusals(t *testing.T) {
	t.Helper()
	if err := ValidateRequest(nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateRequest(nil): got %v", errcode.CodeOf(err))
	}
	if err := ValidateFolder(nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateFolder(nil): got %v", errcode.CodeOf(err))
	}
	if err := ValidateEnvironment(nil); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("ValidateEnvironment(nil): got %v", errcode.CodeOf(err))
	}
	if err := validateAuth(&Auth{Type: AuthInherit}, false); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("validateAuth inherit disallowed: got %v", errcode.CodeOf(err))
	}
	if err := validateAuth(&Auth{Type: "digest"}, true); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("validateAuth unsupported type: got %v", errcode.CodeOf(err))
	}
	envBadName := "inv"
	if err := ValidateEnvironment(&Environment{Schema: 1, Name: envBadName, EnvLabel: "dev", Color: "red"}); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("invalid color: got %v", errcode.CodeOf(err))
	}
	if err := ValidateEnvironment(&Environment{Schema: 1, Name: envBadName, EnvLabel: strings.Repeat("a", MaxLabelRunes+1)}); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("long env_label: got %v", errcode.CodeOf(err))
	}
	if err := ValidateEnvironment(&Environment{Schema: 1, Name: envBadName, EnvLabel: "dev!"}); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("bad env_label char: got %v", errcode.CodeOf(err))
	}
	if err := ValidateOrigins([]string{""}); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("empty origin: got %v", errcode.CodeOf(err))
	}
	badBody := &Body{Kind: BodyJSON, BodyFile: "../escape.json"}
	if err := validateBody(badBody); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("unsafe body_file: got %v", errcode.CodeOf(err))
	}
	reqBad := sampleRequest()
	reqBad.Name = fmt.Sprintf("bad%sname", "\x00")
	if err := ValidateRequest(&reqBad); errcode.CodeOf(err) != errcode.APIClientInvalid {
		t.Fatalf("control char in name: got %v", errcode.CodeOf(err))
	}
}

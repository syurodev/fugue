package hostapi

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"
	"time"

	"connectrpc.com/connect"
	"github.com/google/go-cmp/cmp"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1/apiclientv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

const (
	testAPIProtoHTTP  = "http"
	testAPIAuthBearer = "bearer"
	testAPIBodyText   = "text"
	testAPIScopeWS    = "workspace"
	testAPIMovedReq   = ".fugue/api/users/two.request.yaml"
	testAPIExampleURL = "https://example.com"
)

func boolPtr(b bool) *bool { return &b }

func TestAPIProtoRoundTrips(t *testing.T) {
	t.Parallel()
	assertBodyProtoRoundTrips(t)
	assertAuthProtoRoundTrips(t)
	assertRequestProtoRoundTrip(t)
	assertFolderAndBindingProto(t)
	assertExchangeEventProtoConversions(t)
}

func assertBodyProtoRoundTrips(t *testing.T) {
	t.Helper()
	if protoAPIBody(nil) != nil || apiBodyFromProto(nil) != nil {
		t.Fatal("nil body round-trip must return nil")
	}
	bodies := []*app.APIBody{
		{Kind: "none"},
		{Kind: testAPIBodyText, Text: "hello"},
		{Kind: "json", Text: `{"a":1}`},
		{Kind: "xml", Text: "<root/>"},
		{Kind: "form_urlencoded", Form: []app.APIKeyValue{{Key: "k", Value: "v", Enabled: boolPtr(true)}}},
		{Kind: "file", FilePath: "payload.bin", BodyFile: "payload.bin"},
		{Kind: "multipart", Multipart: []app.APIMultipartPart{
			{Name: "field", Value: "val", Enabled: boolPtr(true)},
			{Name: "upload", FilePath: "upload.txt", ContentType: "text/plain", Enabled: boolPtr(true)},
		}},
		{Kind: "graphql", GraphQL: &app.APIGraphQLBody{Query: "{ me { id } }", Variables: "{}"}},
	}
	for _, b := range bodies {
		got := apiBodyFromProto(protoAPIBody(b))
		if diff := cmp.Diff(b, got); diff != "" {
			t.Fatalf("body %s round-trip diff (-want +got):\n%s", b.Kind, diff)
		}
	}
}

func assertAuthProtoRoundTrips(t *testing.T) {
	t.Helper()
	if protoAPIAuth(nil) != nil || apiAuthFromProto(nil) != nil {
		t.Fatal("nil auth round-trip must return nil")
	}
	auths := []*app.APIAuth{
		{Type: testAPIAuthBearer, Token: "{{tok}}"},
		{Type: "basic", Username: "alice", Password: "{{pw}}"},
		{Type: "api_key", APIKeyName: "X-Api-Key", APIKeyValue: "{{key}}", APIKeyIn: "header"}, // #nosec G101 -- template placeholder.
	}
	for _, a := range auths {
		got := apiAuthFromProto(protoAPIAuth(a))
		if diff := cmp.Diff(a, got); diff != "" {
			t.Fatalf("auth %s round-trip diff (-want +got):\n%s", a.Type, diff)
		}
	}
}

func assertRequestProtoRoundTrip(t *testing.T) {
	t.Helper()
	if apiRequestFromProto(nil).Name != "" || apiEnvironmentFromProto(nil).Name != "" {
		t.Fatal("nil request/env conversion should return zero value")
	}
	if protoAPIVars(nil) != nil || apiVarsFromProto(nil) != nil || protoAPIKVs(nil) != nil || apiKVsFromProto(nil) != nil {
		t.Fatal("empty vars/kvs conversion should return nil")
	}
	vars := []app.APIVariable{{Name: "base", Value: testAPIExampleURL}}
	if diff := cmp.Diff(vars, apiVarsFromProto(protoAPIVars(vars))); diff != "" {
		t.Fatalf("vars round-trip diff:\n%s", diff)
	}

	follow, verify := true, false
	rec := &app.APIRequestRecord{
		Path:  ".fugue/api/get.request.yaml",
		Stamp: app.APIFileStamp{Version: "v1", Size: 42, MtimeNS: 99},
		Request: app.APIRequest{
			Schema: 1, ID: "id-1", Name: "Get", Description: "desc", Protocol: testAPIProtoHTTP,
			Auth:      &app.APIAuth{Type: testAPIAuthBearer, Token: "{{t}}"},
			Variables: vars,
			Extract:   []app.APIExtractRule{{Name: "x", Source: "body", Expression: "$.id", Secret: true}},
			Assert:    []app.APIAssertRule{{Source: "status", Expression: "code", Operator: "eq", Expected: "200"}},
			Target: app.APIHTTPTarget{
				Method: http.MethodPost, URL: "{{base}}/x",
				Query:   []app.APIKeyValue{{Key: "q", Value: "1", Enabled: boolPtr(true)}},
				Headers: []app.APIKeyValue{{Key: "X-A", Value: "b", Enabled: boolPtr(true)}},
				Body:    &app.APIBody{Kind: "json", Text: `{"k":1}`},
				Settings: &app.APIHTTPSettings{
					TimeoutSeconds: 15, FollowRedirects: &follow, VerifyTLS: &verify,
				},
			},
		},
	}
	got := apiRequestFromProto(protoAPIRequestRecord(rec).GetRequest())
	if diff := cmp.Diff(rec.Request, got); diff != "" {
		t.Fatalf("request round-trip diff (-want +got):\n%s", diff)
	}
	nonHTTP := &app.APIRequestRecord{Path: "p", Request: app.APIRequest{Schema: 1, Name: "n", Protocol: "grpc"}}
	if pNon := protoAPIRequestRecord(nonHTTP); pNon.GetRequest().GetHttp() != nil {
		t.Fatalf("non-HTTP target should not populate Http oneof")
	}
	noSettings := apiRequestFromProto(&apiclientv1.ApiRequest{
		Schema: 1, Name: "ns", Protocol: testAPIProtoHTTP,
		Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{Method: http.MethodGet, Url: testAPIExampleURL}},
	})
	if ht, ok := noSettings.Target.(app.APIHTTPTarget); !ok || ht.Settings != nil {
		t.Fatalf("expected nil Settings, got %+v", noSettings.Target)
	}
}

func assertFolderAndBindingProto(t *testing.T) {
	t.Helper()
	if protoAPIFolder(nil) != nil {
		t.Fatal("nil folder should return nil")
	}
	pf := protoAPIFolder(&app.APIFolder{
		Schema:    1,
		Name:      "Users",
		Variables: []app.APIVariable{{Name: "base", Value: testAPIExampleURL}},
		Auth:      &app.APIAuth{Type: testAPIAuthBearer, Token: "{{t}}"},
		Headers:   []app.APIKeyValue{{Key: "X-F", Value: "1", Enabled: boolPtr(true)}},
	})
	if pf.GetName() != "Users" || len(pf.GetVariables()) != 1 || len(pf.GetHeaders()) != 1 {
		t.Fatalf("unexpected protoAPIFolder: %+v", pf)
	}
	sbZero := protoAPISecretBinding(&app.APISecretBinding{WorkspaceID: "ws", RootName: "r", EnvironmentName: testAPIEnvName, VariableName: "v"})
	sbTime := protoAPISecretBinding(&app.APISecretBinding{WorkspaceID: "ws", ApprovedAt: time.UnixMilli(1234)})
	if sbZero.GetApprovedAtMs() != 0 || sbTime.GetApprovedAtMs() != 1234 {
		t.Fatalf("unexpected secret binding timestamps: zero=%d time=%d", sbZero.GetApprovedAtMs(), sbTime.GetApprovedAtMs())
	}
}

func assertExchangeEventProtoConversions(t *testing.T) {
	t.Helper()
	if protoAPIRedirectChain(nil) != nil {
		t.Fatal("empty redirect chain should return nil")
	}
	hops := protoAPIRedirectChain([]app.APIRedirectHop{{StatusCode: 302, URL: "https://b", Downgraded: true}})
	if len(hops) != 1 || hops[0].GetStatusCode() != 302 || !hops[0].GetDowngraded() {
		t.Fatalf("unexpected redirect chain: %+v", hops)
	}
	tim := protoAPITimings(app.APIPhaseTimings{DNSMs: 1, TCPMs: 2, TLSMs: 3, FirstByteMs: 4, TotalMs: 5})
	if tim.GetDnsMs() != 1 || tim.GetTotalMs() != 5 {
		t.Fatalf("unexpected timings: %+v", tim)
	}
}

func TestAPIClientCRUDAndBindingsRPCs(t *testing.T) {
	t.Parallel()
	rootDir := t.TempDir()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, rootDir)
	hostApp, hcApp := newTestClient(t, v.sockPath)
	if _, err := hostApp.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	api := apiclientv1connect.NewApiClientServiceClient(hcApp, testBaseURL)

	seedFolderAndBrokenRequest(t, rootDir)
	assertCollectionAndRequestCRUD(t, api, wsID)
	assertEnvCancelAndCookiesRPCs(t, api, wsID)
	assertSecretBindingsTwoRootsAndCLI(t, v.sockPath, api, wsID)
	assertHandlerResolveUnavailable(t)
	assertHandlerUnauthErrors(t, v.sockPath, wsID)
	assertHandlerValidationErrors(t, api, wsID)
}

func seedFolderAndBrokenRequest(t *testing.T, rootDir string) {
	t.Helper()
	usersDir := filepath.Join(rootDir, ".fugue", "api", "users")
	if err := os.MkdirAll(usersDir, 0o700); err != nil {
		t.Fatalf("mkdir users: %v", err)
	}
	if err := os.WriteFile(filepath.Join(usersDir, "collection.yaml"), []byte("schema: 1\nname: Users\n"), 0o600); err != nil {
		t.Fatalf("write collection.yaml: %v", err)
	}
	if err := os.WriteFile(filepath.Join(rootDir, ".fugue", "api", "broken.request.yaml"), []byte(":::bad"), 0o600); err != nil {
		t.Fatalf("write broken: %v", err)
	}
	dup := "schema: 1\nid: 01955c6e-1111-7000-8000-000000000001\nname: Dup\nprotocol: http\ntarget:\n  method: GET\n  url: https://example.com\n"
	if err := os.WriteFile(filepath.Join(rootDir, ".fugue", "api", "d1.request.yaml"), []byte(dup), 0o600); err != nil {
		t.Fatalf("write d1: %v", err)
	}
	if err := os.WriteFile(filepath.Join(rootDir, ".fugue", "api", "d2.request.yaml"), []byte(dup), 0o600); err != nil {
		t.Fatalf("write d2: %v", err)
	}
}

func assertCollectionAndRequestCRUD(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	saved, err := api.SaveRequest(t.Context(), connect.NewRequest(&apiclientv1.SaveRequestRequest{
		WorkspaceId: wsID, Path: ".fugue/api/users/one.request.yaml",
		Request: &apiclientv1.ApiRequest{
			Schema: 1, Name: "One", Protocol: testAPIProtoHTTP,
			Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{Method: http.MethodGet, Url: testAPIExampleURL}},
		},
	}))
	if err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	listCol, err := api.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: wsID}))
	if err != nil || len(listCol.Msg.GetFolders()) == 0 || len(listCol.Msg.GetBrokenFiles()) == 0 || len(listCol.Msg.GetDuplicateIds()) == 0 {
		t.Fatalf("ListCollections = (folders=%d broken=%d dup=%d, err=%v)", len(listCol.Msg.GetFolders()), len(listCol.Msg.GetBrokenFiles()), len(listCol.Msg.GetDuplicateIds()), err)
	}
	moved, err := api.MoveRequest(t.Context(), connect.NewRequest(&apiclientv1.MoveRequestRequest{
		WorkspaceId: wsID, FromPath: ".fugue/api/users/one.request.yaml", ToPath: testAPIMovedReq,
		BaseVersion: saved.Msg.GetRecord().GetStamp().GetVersion(),
	}))
	if err != nil {
		t.Fatalf("MoveRequest: %v", err)
	}
	if prev, perr := api.PreviewRequest(t.Context(), connect.NewRequest(&apiclientv1.PreviewRequestRequest{
		WorkspaceId: wsID, Path: testAPIMovedReq,
	})); perr != nil || prev.Msg.GetUrl() != testAPIExampleURL {
		t.Fatalf("PreviewRequest = (%v, %v)", prev, perr)
	}
	if _, derr := api.DeleteRequest(t.Context(), connect.NewRequest(&apiclientv1.DeleteRequestRequest{
		WorkspaceId: wsID, Path: testAPIMovedReq, BaseVersion: moved.Msg.GetRecord().GetStamp().GetVersion(),
	})); derr != nil {
		t.Fatalf("DeleteRequest: %v", derr)
	}
	if _, derr := api.DeleteRequest(t.Context(), connect.NewRequest(&apiclientv1.DeleteRequestRequest{
		WorkspaceId: wsID, Path: testAPIMovedReq,
	})); connect.CodeOf(derr) != connect.CodeNotFound {
		t.Fatalf("DeleteRequest missing = %v, want not_found", derr)
	}
	if _, merr := api.MoveRequest(t.Context(), connect.NewRequest(&apiclientv1.MoveRequestRequest{
		WorkspaceId: wsID, FromPath: ".fugue/api/users/missing.request.yaml", ToPath: ".fugue/api/users/x.request.yaml",
	})); connect.CodeOf(merr) != connect.CodeNotFound {
		t.Fatalf("MoveRequest missing = %v, want not_found", merr)
	}
}

func assertEnvCancelAndCookiesRPCs(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	savedEnv, err := api.SaveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SaveEnvironmentRequest{
		WorkspaceId: wsID, Name: "qa", Environment: &apiclientv1.ApiEnvironment{Schema: 1, Name: "qa", EnvLabel: "qa"},
	}))
	if err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	if _, derr := api.DeleteEnvironment(t.Context(), connect.NewRequest(&apiclientv1.DeleteEnvironmentRequest{
		WorkspaceId: wsID, Name: "qa", BaseVersion: savedEnv.Msg.GetRecord().GetStamp().GetVersion(),
	})); derr != nil {
		t.Fatalf("DeleteEnvironment: %v", derr)
	}
	if _, derr := api.DeleteEnvironment(t.Context(), connect.NewRequest(&apiclientv1.DeleteEnvironmentRequest{
		WorkspaceId: wsID, Name: "qa",
	})); connect.CodeOf(derr) != connect.CodeNotFound {
		t.Fatalf("DeleteEnvironment missing = %v, want not_found", derr)
	}
	cancelRes, cerr := api.Cancel(t.Context(), connect.NewRequest(&apiclientv1.CancelRequest{ExchangeId: "absent-ex-id"}))
	if cerr != nil || cancelRes.Msg.GetCanceled() {
		t.Fatalf("Cancel = (%v, %v)", cancelRes, cerr)
	}
	if _, ckErr := api.ClearCookies(t.Context(), connect.NewRequest(&apiclientv1.ClearCookiesRequest{WorkspaceId: wsID, EnvironmentName: testAPIEnvName})); ckErr != nil {
		t.Fatalf("ClearCookies: %v", ckErr)
	}
}

func assertSecretBindingsTwoRootsAndCLI(t *testing.T, sockPath string, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	if _, err := api.ApproveSecretBinding(t.Context(), connect.NewRequest(&apiclientv1.ApproveSecretBindingRequest{
		WorkspaceId: wsID, RootName: workspaceTestMainRoot, EnvironmentName: testAPIEnvName, VariableName: "tok", SecretRef: "r1", SecretScope: testAPIScopeWS,
	})); err != nil {
		t.Fatalf("ApproveSecretBinding: %v", err)
	}
	listA, err := api.ListSecretBindings(t.Context(), connect.NewRequest(&apiclientv1.ListSecretBindingsRequest{WorkspaceId: wsID, RootName: workspaceTestMainRoot}))
	if err != nil || len(listA.Msg.GetBindings()) != 1 {
		t.Fatalf("ListSecretBindings(main) = (%v, %v)", listA, err)
	}
	listB, err := api.ListSecretBindings(t.Context(), connect.NewRequest(&apiclientv1.ListSecretBindingsRequest{WorkspaceId: wsID, RootName: "other-root"}))
	if err != nil || len(listB.Msg.GetBindings()) != 0 {
		t.Fatalf("ListSecretBindings(other-root) = (%v, %v)", listB, err)
	}
	hostCLI, hcCLI := newTestClient(t, sockPath)
	if _, cerr := hostCLI.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); cerr != nil {
		t.Fatalf("Hello cli: %v", cerr)
	}
	apiCLI := apiclientv1connect.NewApiClientServiceClient(hcCLI, testBaseURL)
	if _, lerr := apiCLI.ListSecretBindings(t.Context(), connect.NewRequest(&apiclientv1.ListSecretBindingsRequest{WorkspaceId: wsID})); connect.CodeOf(lerr) != connect.CodePermissionDenied {
		t.Fatalf("non-app ListSecretBindings = %v, want permission_denied", lerr)
	}
}

func assertHandlerResolveUnavailable(t *testing.T) {
	t.Helper()
	h := &apiClientHandler{}
	if _, _, err := h.resolve(t.Context()); connect.CodeOf(err) != connect.CodeInternal {
		t.Fatalf("nil backend resolve = %v, want internal", err)
	}
}

func assertHandlerUnauthErrors(t *testing.T, sockPath, wsID string) {
	t.Helper()
	_, anonHTTP := newTestClient(t, sockPath)
	anon := apiclientv1connect.NewApiClientServiceClient(anonHTTP, testBaseURL)
	if _, err := anon.Cancel(t.Context(), connect.NewRequest(&apiclientv1.CancelRequest{ExchangeId: "x"})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("anon Cancel = %v, want permission_denied", err)
	}
	if _, err := anon.ClearCookies(t.Context(), connect.NewRequest(&apiclientv1.ClearCookiesRequest{WorkspaceId: wsID})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("anon ClearCookies = %v, want permission_denied", err)
	}
	if _, err := anon.RegisterSaveGrant(t.Context(), connect.NewRequest(&apiclientv1.RegisterSaveGrantRequest{WorkspaceId: wsID, Path: "rel.bin"})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("anon RegisterSaveGrant = %v, want permission_denied", err)
	}
	if _, err := anon.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: wsID})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("anon ListCollections = %v, want permission_denied", err)
	}
	sendStream, serr := anon.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{WorkspaceId: wsID}))
	if serr == nil {
		_, serr = collectSendStream(t, sendStream)
	}
	if connect.CodeOf(serr) != connect.CodePermissionDenied {
		t.Fatalf("anon Send = %v, want permission_denied", serr)
	}
}

func assertHandlerValidationErrors(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	assertHandlerValidationErrorsPartA(t, api, wsID)
	assertHandlerValidationErrorsPartB(t, api, wsID)
}

func assertHandlerValidationErrorsPartA(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	if _, err := api.RegisterSaveGrant(t.Context(), connect.NewRequest(&apiclientv1.RegisterSaveGrantRequest{WorkspaceId: wsID, Path: "relative.bin"})); err == nil {
		t.Fatal("relative RegisterSaveGrant unexpectedly succeeded")
	}
	if _, err := api.GetRequest(t.Context(), connect.NewRequest(&apiclientv1.GetRequestRequest{WorkspaceId: wsID, Path: ".fugue/api/missing.request.yaml"})); err == nil {
		t.Fatal("missing GetRequest unexpectedly succeeded")
	}
	if _, err := api.PreviewRequest(t.Context(), connect.NewRequest(&apiclientv1.PreviewRequestRequest{WorkspaceId: wsID, Path: ".fugue/api/missing.request.yaml"})); err == nil {
		t.Fatal("missing PreviewRequest unexpectedly succeeded")
	}
	if _, err := api.SaveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SaveEnvironmentRequest{WorkspaceId: wsID, Name: "../bad"})); err == nil {
		t.Fatal("bad SaveEnvironment unexpectedly succeeded")
	}
	if _, err := api.ApproveSecretBinding(t.Context(), connect.NewRequest(&apiclientv1.ApproveSecretBindingRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty ApproveSecretBinding unexpectedly succeeded")
	}
	if _, err := api.SetActiveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SetActiveEnvironmentRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty SetActiveEnvironment unexpectedly succeeded")
	}
}

func assertHandlerValidationErrorsPartB(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	if _, err := api.GetActiveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.GetActiveEnvironmentRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty GetActiveEnvironment unexpectedly succeeded")
	}
	if _, err := api.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty ListCollections unexpectedly succeeded")
	}
	if _, err := api.ListEnvironments(t.Context(), connect.NewRequest(&apiclientv1.ListEnvironmentsRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty ListEnvironments unexpectedly succeeded")
	}
	if _, err := api.SaveRequest(t.Context(), connect.NewRequest(&apiclientv1.SaveRequestRequest{WorkspaceId: wsID, Path: "../bad.request.yaml"})); err == nil {
		t.Fatal("bad SaveRequest unexpectedly succeeded")
	}
	if _, err := api.ListSecretBindings(t.Context(), connect.NewRequest(&apiclientv1.ListSecretBindingsRequest{WorkspaceId: ""})); err == nil {
		t.Fatal("empty ListSecretBindings unexpectedly succeeded")
	}
	if _, err := api.ClearCookies(t.Context(), connect.NewRequest(&apiclientv1.ClearCookiesRequest{WorkspaceId: wsID})); err != nil {
		t.Fatalf("ClearCookies all envs = %v, want nil", err)
	}
}

func TestAPIClientSendStreamingEventsRPC(t *testing.T) {
	t.Parallel()
	plainSrv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/redir" {
			http.Redirect(w, r, "/ok", http.StatusFound)
			return
		}
		w.WriteHeader(http.StatusOK)
		if _, err := w.Write([]byte("stream-ok")); err != nil {
			return
		}
	}))
	t.Cleanup(plainSrv.Close)
	tlsSrv := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, plainSrv.URL+"/ok", http.StatusFound)
	}))
	t.Cleanup(tlsSrv.Close)

	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	hostApp, hcApp := newTestClient(t, v.sockPath)
	if _, err := hostApp.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	api := apiclientv1connect.NewApiClientServiceClient(hcApp, testBaseURL)

	assertHostAPISendWithSaveGrant(t, api, wsID, plainSrv.URL+"/redir")
	assertHostAPISendWarningAndConfirm(t, api, wsID, tlsSrv.URL)
	assertHostAPISendTLSError(t, api, wsID, tlsSrv.URL)
}

func collectSendStream(t *testing.T, stream *connect.ServerStreamForClient[apiclientv1.SendResponse]) ([]*apiclientv1.SendResponse, error) {
	t.Helper()
	var events []*apiclientv1.SendResponse
	for stream.Receive() {
		events = append(events, stream.Msg())
	}
	err := stream.Err()
	if cerr := stream.Close(); cerr != nil && err == nil {
		err = cerr
	}
	return events, err
}

func assertHostAPISendWithSaveGrant(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID, targetURL string) {
	t.Helper()
	savePath := filepath.Join(t.TempDir(), "saved.bin")
	grant, err := api.RegisterSaveGrant(t.Context(), connect.NewRequest(&apiclientv1.RegisterSaveGrantRequest{
		WorkspaceId: wsID, Path: savePath,
	}))
	if err != nil {
		t.Fatalf("RegisterSaveGrant: %v", err)
	}
	stream, err := api.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{
		WorkspaceId: wsID, SaveGrantToken: grant.Msg.GetToken(),
		InlineRequest: &apiclientv1.ApiRequest{
			Schema: 1, Name: "ok", Protocol: testAPIProtoHTTP,
			Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{Method: http.MethodGet, Url: targetURL}},
		},
	}))
	if err != nil {
		t.Fatalf("Send: %v", err)
	}
	evs, serr := collectSendStream(t, stream)
	if serr != nil || len(evs) < 5 {
		t.Fatalf("Send stream = (len=%d, err=%v)", len(evs), serr)
	}
	last := evs[len(evs)-1]
	if last.GetClosed() == nil || !last.GetClosed().GetSavedToFile() || len(last.GetClosed().GetRedirectChain()) != 1 {
		t.Fatalf("unexpected closed event: %+v", last)
	}
}

func assertHostAPISendWarningAndConfirm(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID, tlsURL string) {
	t.Helper()
	noVerify := false
	req := &apiclientv1.ApiRequest{
		Schema: 1, Name: "warn", Protocol: testAPIProtoHTTP,
		Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{
			Method: http.MethodGet, Url: tlsURL, Settings: &apiclientv1.ApiHttpSettings{VerifyTls: &noVerify},
		}},
	}
	stream1, err := api.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{WorkspaceId: wsID, InlineRequest: req}))
	if err != nil {
		t.Fatalf("Send1: %v", err)
	}
	evs1, err1 := collectSendStream(t, stream1)
	if err1 != nil || len(evs1) != 1 || evs1[0].GetWarningRequired() == nil {
		t.Fatalf("expected warning_required, got (%v, %v)", evs1, err1)
	}
	tok := evs1[0].GetWarningRequired().GetConfirmationToken()

	stream2, err := api.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{
		WorkspaceId: wsID, WarningConfirmationToken: tok, InlineRequest: req,
	}))
	if err != nil {
		t.Fatalf("Send2: %v", err)
	}
	evs2, err2 := collectSendStream(t, stream2)
	if err2 != nil {
		t.Fatalf("Send2 stream err: %v", err2)
	}
	var sawWarn bool
	for _, ev := range evs2 {
		if ev.GetWarning() != nil && ev.GetWarning().GetCode() == "https_downgrade" {
			sawWarn = true
		}
	}
	if !sawWarn {
		t.Fatalf("expected https_downgrade warning event in %+v", evs2)
	}
}

func assertHostAPISendTLSError(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID, tlsURL string) {
	t.Helper()
	stream, err := api.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{
		WorkspaceId: wsID,
		InlineRequest: &apiclientv1.ApiRequest{
			Schema: 1, Name: "tls-err", Protocol: testAPIProtoHTTP,
			Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{Method: http.MethodGet, Url: tlsURL}},
		},
	}))
	if err != nil {
		t.Fatalf("Send open stream: %v", err)
	}
	evs, serr := collectSendStream(t, stream)
	if serr == nil {
		t.Fatal("expected TLS failure error from Send")
	}
	var sawErrEv bool
	for _, ev := range evs {
		if ev.GetError() != nil && ev.GetError().GetCode() == string(errcode.APIClientTLSFailed) {
			sawErrEv = true
		}
	}
	if !sawErrEv {
		t.Fatalf("expected error event with apiclient.tls_failed, got %+v", evs)
	}
}

package hostapi

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/testutil/cheapvault"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1/apiclientv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

const testAPIBodyKindJSON = "json"

func TestAPIClientS1CHistoryCurlAndProtocolsRPCs(t *testing.T) {
	t.Parallel()
	rootDir := t.TempDir()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, rootDir)

	hostApp, hcApp := newTestClient(t, v.sockPath)
	if _, err := hostApp.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	api := apiclientv1connect.NewApiClientServiceClient(hcApp, testBaseURL)
	vaultClient := vaultv1connect.NewVaultServiceClient(hcApp, testBaseURL)

	assertHostAPIListProtocols(t, api)
	assertHostAPIParseCurl(t, api)
	assertHostAPIExportCurl(t, api, wsID)
	assertHostAPIHistoryLifecycle(t, api, vaultClient, wsID)
	assertHostAPIS1CUnauthDenied(t, v.sockPath, wsID)
}

func assertHostAPIListProtocols(t *testing.T, api apiclientv1connect.ApiClientServiceClient) {
	t.Helper()
	res, err := api.ListProtocols(t.Context(), connect.NewRequest(&apiclientv1.ListProtocolsRequest{}))
	if err != nil {
		t.Fatalf("ListProtocols: %v", err)
	}
	if len(res.Msg.GetProtocols()) != 1 || res.Msg.GetProtocols()[0].GetId() != testAPIProtoHTTP {
		t.Fatalf("unexpected protocols: %+v", res.Msg.GetProtocols())
	}
	caps := res.Msg.GetProtocols()[0].GetCapabilities()
	if !caps.GetSupportsBody() || !caps.GetSupportsAuth() || caps.GetSupportsStreaming() {
		t.Fatalf("unexpected capabilities: %+v", caps)
	}
}

func assertHostAPIParseCurl(t *testing.T, api apiclientv1connect.ApiClientServiceClient) {
	t.Helper()
	planted := "sent-rpc-" + strings.Repeat("7", 12)
	parsed, err := api.ParseCurl(t.Context(), connect.NewRequest(&apiclientv1.ParseCurlRequest{
		Command: `curl -X POST --unknown=dropval -H "Authorization: Bearer ` + planted + `" -d '{"a":1}' https://api.example.com/v1/items`,
	}))
	if err != nil {
		t.Fatalf("ParseCurl: %v", err)
	}
	if len(parsed.Msg.GetPendingSecrets()) == 0 || len(parsed.Msg.GetDroppedFlags()) != 1 {
		t.Fatalf("unexpected ParseCurl result: %+v", parsed.Msg)
	}
	if strings.Contains(parsed.Msg.GetRequest().GetAuth().GetToken(), planted) {
		t.Fatal("planted sentinel leaked in ParseCurl response")
	}
}

func assertHostAPIExportCurl(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	if _, err := api.SaveRequest(t.Context(), connect.NewRequest(&apiclientv1.SaveRequestRequest{
		WorkspaceId: wsID,
		Path:        ".fugue/api/export.request.yaml",
		Request: &apiclientv1.ApiRequest{
			Schema: 1, Name: "Exported", Protocol: testAPIProtoHTTP,
			Target: &apiclientv1.ApiRequest_Http{
				Http: &apiclientv1.ApiHttpTarget{
					Method: http.MethodPost, Url: "https://api.example.com/v1/items",
					Body: &apiclientv1.ApiBody{Kind: testAPIBodyKindJSON, Text: `{"ok":true}`},
				},
			},
			Auth: &apiclientv1.ApiAuth{Type: testAPIAuthBearer, Token: testAPITokenPlaceholder()},
		},
	})); err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	if _, err := api.SaveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SaveEnvironmentRequest{
		WorkspaceId: wsID,
		Name:        testAPIEnvName,
		Environment: &apiclientv1.ApiEnvironment{
			Schema: 1, Name: testAPIEnvName, EnvLabel: testAPIEnvName,
			Variables: []*apiclientv1.ApiEnvVariable{
				{Name: testAPISecretRef, Secret: true, SecretRef: "tok_ref", SecretScope: testAPIScopeWS},
			},
		},
	})); err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	exported, err := api.ExportCurl(t.Context(), connect.NewRequest(&apiclientv1.ExportCurlRequest{
		WorkspaceId: wsID, Path: ".fugue/api/export.request.yaml", EnvironmentName: testAPIEnvName,
	}))
	if err != nil {
		t.Fatalf("ExportCurl: %v", err)
	}
	if !strings.Contains(exported.Msg.GetCommand(), "${"+testAPISecretRef+"}") {
		t.Fatalf("expected secret variable placeholder in exported command %q", exported.Msg.GetCommand())
	}
}

func assertHostAPIHistoryLifecycle(t *testing.T, api apiclientv1connect.ApiClientServiceClient, vaultClient vaultv1connect.VaultServiceClient, wsID string) {
	t.Helper()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusCreated)
		if _, werr := w.Write([]byte(`{"created":true}`)); werr != nil {
			t.Errorf("write response: %v", werr)
		}
	}))
	defer srv.Close()

	stream, err := api.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{
		WorkspaceId: wsID, EnvironmentName: testAPIEnvName,
		InlineRequest: &apiclientv1.ApiRequest{
			Schema: 1, Name: "HistoryCheck", Protocol: testAPIProtoHTTP,
			Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{Method: http.MethodPost, Url: srv.URL}},
		},
	}))
	if err != nil {
		t.Fatalf("Send: %v", err)
	}
	evs, serr := collectSendStream(t, stream)
	if serr != nil || len(evs) == 0 || evs[len(evs)-1].GetClosed() == nil {
		t.Fatalf("collectSendStream = (len=%d, err=%v)", len(evs), serr)
	}
	histID := assertHistoryListedAndFetched(t, api, wsID)
	assertHistoryLockedVaultAndClear(t, api, vaultClient, wsID, histID)
}

func assertHistoryListedAndFetched(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) string {
	t.Helper()
	listRes, err := api.ListHistory(t.Context(), connect.NewRequest(&apiclientv1.ListHistoryRequest{WorkspaceId: wsID, Limit: 10}))
	if err != nil || len(listRes.Msg.GetEntries()) != 1 {
		t.Fatalf("ListHistory = (%+v, %v)", listRes, err)
	}
	histID := listRes.Msg.GetEntries()[0].GetHistoryId()
	entryRes, err := api.GetHistoryEntry(t.Context(), connect.NewRequest(&apiclientv1.GetHistoryEntryRequest{
		WorkspaceId: wsID, HistoryId: histID,
	}))
	if err != nil {
		t.Fatalf("GetHistoryEntry: %v", err)
	}
	if string(entryRes.Msg.GetEntry().GetResponseBody()) != `{"created":true}` {
		t.Fatalf("unexpected response body: %q", string(entryRes.Msg.GetEntry().GetResponseBody()))
	}
	return histID
}

func assertHistoryLockedVaultAndClear(t *testing.T, api apiclientv1connect.ApiClientServiceClient, vaultClient vaultv1connect.VaultServiceClient, wsID, histID string) {
	t.Helper()
	if _, lerr := vaultClient.Lock(t.Context(), connect.NewRequest(&vaultv1.LockRequest{})); lerr != nil {
		t.Fatalf("Lock: %v", lerr)
	}
	lockedList, err := api.ListHistory(t.Context(), connect.NewRequest(&apiclientv1.ListHistoryRequest{WorkspaceId: wsID}))
	if err != nil || len(lockedList.Msg.GetEntries()) != 1 {
		t.Fatalf("ListHistory while locked = (%+v, %v)", lockedList, err)
	}
	if !lockedList.Msg.GetEntries()[0].GetDetailsSealed() || lockedList.Msg.GetEntries()[0].GetDisplayUrl() != "" {
		t.Fatalf("locked summary should hide sealed details: %+v", lockedList.Msg.GetEntries()[0])
	}
	if _, gerr := api.GetHistoryEntry(t.Context(), connect.NewRequest(&apiclientv1.GetHistoryEntryRequest{
		WorkspaceId: wsID, HistoryId: histID,
	})); connect.CodeOf(gerr) != connect.CodeFailedPrecondition {
		t.Fatalf("GetHistoryEntry while locked code = %v, want failed_precondition", connect.CodeOf(gerr))
	}
	if _, cerr := api.ClearHistory(t.Context(), connect.NewRequest(&apiclientv1.ClearHistoryRequest{WorkspaceId: wsID})); connect.CodeOf(cerr) != connect.CodeFailedPrecondition {
		t.Fatalf("ClearHistory while locked code = %v, want failed_precondition", connect.CodeOf(cerr))
	}
	if _, uerr := vaultClient.Unlock(t.Context(), connect.NewRequest(&vaultv1.UnlockRequest{Passphrase: []byte(cheapvault.MasterPassword)})); uerr != nil {
		t.Fatalf("Unlock: %v", uerr)
	}
	clr, err := api.ClearHistory(t.Context(), connect.NewRequest(&apiclientv1.ClearHistoryRequest{WorkspaceId: wsID}))
	if err != nil || clr.Msg.GetDeleted() != 1 {
		t.Fatalf("ClearHistory = (%+v, %v)", clr, err)
	}
}

func assertHostAPIS1CUnauthDenied(t *testing.T, sockPath, wsID string) {
	t.Helper()
	_, anonHTTP := newTestClient(t, sockPath)
	anon := apiclientv1connect.NewApiClientServiceClient(anonHTTP, testBaseURL)
	if _, err := anon.ListHistory(t.Context(), connect.NewRequest(&apiclientv1.ListHistoryRequest{WorkspaceId: wsID})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth ListHistory code = %v, want permission_denied", connect.CodeOf(err))
	}
	if _, err := anon.GetHistoryEntry(t.Context(), connect.NewRequest(&apiclientv1.GetHistoryEntryRequest{WorkspaceId: wsID, HistoryId: "x"})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth GetHistoryEntry code = %v, want permission_denied", connect.CodeOf(err))
	}
	if _, err := anon.ClearHistory(t.Context(), connect.NewRequest(&apiclientv1.ClearHistoryRequest{WorkspaceId: wsID})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth ClearHistory code = %v, want permission_denied", connect.CodeOf(err))
	}
	if _, err := anon.ParseCurl(t.Context(), connect.NewRequest(&apiclientv1.ParseCurlRequest{Command: "curl https://example.com"})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth ParseCurl code = %v, want permission_denied", connect.CodeOf(err))
	}
	if _, err := anon.ExportCurl(t.Context(), connect.NewRequest(&apiclientv1.ExportCurlRequest{WorkspaceId: wsID})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth ExportCurl code = %v, want permission_denied", connect.CodeOf(err))
	}
	if _, err := anon.ListProtocols(t.Context(), connect.NewRequest(&apiclientv1.ListProtocolsRequest{})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("unauth ListProtocols code = %v, want permission_denied", connect.CodeOf(err))
	}
}

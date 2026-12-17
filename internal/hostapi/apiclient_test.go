package hostapi

import (
	"bytes"
	"net/http"
	"path/filepath"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	apiclientv1 "github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/apiclient/v1/apiclientv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

const (
	testAPIEnvName   = "dev"
	testAPISecretRef = "api_token"
	testAPIReqPath   = ".fugue/api/me.request.yaml"
	testAPIPlanted   = "api-client-planted-secret-99887766"
)

func testAPITokenPlaceholder() string { return "{{" + testAPISecretRef + "}}" }

func TestAPIE04NoRPCReturnsSecretValue(t *testing.T) {
	t.Parallel()
	assertAPIProtoHasNoSecretValueField(t)

	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	plantAPISecret(t, hc, wsID)
	api := apiclientv1connect.NewApiClientServiceClient(hc, testBaseURL)
	seedAPIResources(t, api, wsID)
	assertAPIResponsesClean(t, api, wsID)
	assertAPILockedAndAuth(t, vaultv1connect.NewVaultServiceClient(hc, testBaseURL), api, v.sockPath, wsID)
}

func assertAPIProtoHasNoSecretValueField(t *testing.T) {
	t.Helper()
	svcDesc := apiclientv1.File_fugue_apiclient_v1_apiclient_proto.Services().ByName("ApiClientService")
	if svcDesc == nil {
		t.Fatal("ApiClientService descriptor missing")
	}
	methods := svcDesc.Methods()
	if methods.Len() != 23 {
		t.Fatalf("expected exactly 23 RPCs, got %d", methods.Len())
	}
	for i := range methods.Len() {
		assertNoSecretValueField(t, methods.Get(i).Output(), map[protoreflect.FullName]bool{})
	}
}

func plantAPISecret(t *testing.T, hc *http.Client, wsID string) {
	t.Helper()
	secretsClient := secretsv1connect.NewSecretServiceClient(hc, testBaseURL)
	if _, err := secretsClient.PutSecret(t.Context(), connect.NewRequest(&secretsv1.PutSecretRequest{
		CommandId: "cmd-api-secret-1",
		ScopeKind: secretsv1.SecretScopeKind_SECRET_SCOPE_KIND_WORKSPACE,
		ScopeId:   wsID,
		Name:      testAPISecretRef,
		Value:     []byte(testAPIPlanted),
	})); err != nil {
		t.Fatalf("PutSecret: %v", err)
	}
}

func seedAPIResources(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	envRes, err := api.SaveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SaveEnvironmentRequest{
		WorkspaceId: wsID,
		Name:        testAPIEnvName,
		Environment: &apiclientv1.ApiEnvironment{
			Schema:   1,
			Name:     testAPIEnvName,
			EnvLabel: testAPIEnvName,
			Origins:  []string{"https://api.example.com"},
			Variables: []*apiclientv1.ApiEnvVariable{
				{Name: "base_url", Value: "https://api.example.com"},
				{Name: testAPISecretRef, Secret: true, SecretRef: testAPISecretRef, SecretScope: "workspace"},
			},
		},
	}))
	if err != nil {
		t.Fatalf("SaveEnvironment: %v", err)
	}
	assertNoPlantedBytes(t, "SaveEnvironment", envRes.Msg)
	if _, setErr := api.SetActiveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.SetActiveEnvironmentRequest{
		WorkspaceId: wsID, EnvironmentName: testAPIEnvName,
	})); setErr != nil {
		t.Fatalf("SetActiveEnvironment: %v", setErr)
	}
	activeRes, err := api.GetActiveEnvironment(t.Context(), connect.NewRequest(&apiclientv1.GetActiveEnvironmentRequest{WorkspaceId: wsID}))
	if err != nil || activeRes.Msg.GetEnvironmentName() != testAPIEnvName {
		t.Fatalf("GetActiveEnvironment = (%v, %v)", activeRes, err)
	}
	reqRes, err := api.SaveRequest(t.Context(), connect.NewRequest(&apiclientv1.SaveRequestRequest{
		WorkspaceId: wsID,
		Path:        testAPIReqPath,
		Request: &apiclientv1.ApiRequest{
			Schema:   1,
			Name:     "Me",
			Protocol: "http",
			Auth:     &apiclientv1.ApiAuth{Type: "bearer", Token: testAPITokenPlaceholder()},
			Target: &apiclientv1.ApiRequest_Http{Http: &apiclientv1.ApiHttpTarget{
				Method:  "GET",
				Url:     "{{base_url}}/me",
				Headers: []*apiclientv1.ApiKeyValue{{Key: "Authorization", Value: "Bearer " + testAPITokenPlaceholder()}},
			}},
		},
	}))
	if err != nil {
		t.Fatalf("SaveRequest: %v", err)
	}
	assertNoPlantedBytes(t, "SaveRequest", reqRes.Msg)
}

func assertAPIResponsesClean(t *testing.T, api apiclientv1connect.ApiClientServiceClient, wsID string) {
	t.Helper()
	listCol, err := api.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: wsID}))
	if err != nil {
		t.Fatalf("ListCollections: %v", err)
	}
	assertNoPlantedBytes(t, "ListCollections", listCol.Msg)
	getReq, err := api.GetRequest(t.Context(), connect.NewRequest(&apiclientv1.GetRequestRequest{WorkspaceId: wsID, Path: testAPIReqPath}))
	if err != nil {
		t.Fatalf("GetRequest: %v", err)
	}
	assertNoPlantedBytes(t, "GetRequest", getReq.Msg)
	listEnv, err := api.ListEnvironments(t.Context(), connect.NewRequest(&apiclientv1.ListEnvironmentsRequest{WorkspaceId: wsID}))
	if err != nil {
		t.Fatalf("ListEnvironments: %v", err)
	}
	assertNoPlantedBytes(t, "ListEnvironments", listEnv.Msg)
	preview, err := api.PreviewRequest(t.Context(), connect.NewRequest(&apiclientv1.PreviewRequestRequest{WorkspaceId: wsID, Path: testAPIReqPath}))
	if err != nil {
		t.Fatalf("PreviewRequest: %v", err)
	}
	assertNoPlantedBytes(t, "PreviewRequest", preview.Msg)
	if preview.Msg.GetAuth().GetToken() != testAPITokenPlaceholder() {
		t.Fatalf("PreviewRequest resolved secret placeholder: got %q", preview.Msg.GetAuth().GetToken())
	}
}

func assertAPILockedAndAuth(t *testing.T, vc vaultv1connect.VaultServiceClient, api apiclientv1connect.ApiClientServiceClient, sockPath, wsID string) {
	t.Helper()
	if _, err := vc.Lock(t.Context(), connect.NewRequest(&vaultv1.LockRequest{})); err != nil {
		t.Fatalf("Lock: %v", err)
	}
	if _, err := api.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: wsID})); err != nil {
		t.Fatalf("ListCollections while locked: %v", err)
	}
	if _, err := api.PreviewRequest(t.Context(), connect.NewRequest(&apiclientv1.PreviewRequestRequest{WorkspaceId: wsID, Path: testAPIReqPath})); err != nil {
		t.Fatalf("PreviewRequest while locked: %v", err)
	}
	_, anonHTTP := newTestClient(t, sockPath)
	anon := apiclientv1connect.NewApiClientServiceClient(anonHTTP, testBaseURL)
	if _, err := anon.ListCollections(t.Context(), connect.NewRequest(&apiclientv1.ListCollectionsRequest{WorkspaceId: wsID})); err == nil {
		t.Fatal("expected unauthenticated ListCollections to fail")
	} else if connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("expected permission_denied, got %v (%v)", connect.CodeOf(err), err)
	}
}

func assertNoSecretValueField(t *testing.T, msg protoreflect.MessageDescriptor, seen map[protoreflect.FullName]bool) {
	t.Helper()
	if seen[msg.FullName()] {
		return
	}
	seen[msg.FullName()] = true
	fields := msg.Fields()
	for i := range fields.Len() {
		f := fields.Get(i)
		name := strings.ToLower(string(f.Name()))
		if strings.Contains(name, "secret_value") || name == "secret_plaintext" {
			t.Fatalf("response message %s contains forbidden field %s", msg.FullName(), f.Name())
		}
		if f.Kind() == protoreflect.MessageKind {
			assertNoSecretValueField(t, f.Message(), seen)
		}
	}
}

func assertNoPlantedBytes(t *testing.T, rpc string, msg proto.Message) {
	t.Helper()
	wire, err := proto.Marshal(msg)
	if err != nil {
		t.Fatalf("%s marshal: %v", rpc, err)
	}
	if bytes.Contains(wire, []byte(testAPIPlanted)) {
		t.Fatalf("%s response contained planted secret value", rpc)
	}
}

func TestAPISaveGrantEnforcement(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	wsID := v.workspaceWithRoot(t, t.TempDir())
	hostApp, hcApp := newTestClient(t, v.sockPath)
	if _, err := hostApp.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	apiApp := apiclientv1connect.NewApiClientServiceClient(hcApp, testBaseURL)

	hostCLI, hcCLI := newTestClient(t, v.sockPath)
	if _, err := hostCLI.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatalf("Hello cli: %v", err)
	}
	apiCLI := apiclientv1connect.NewApiClientServiceClient(hcCLI, testBaseURL)

	savePath := filepath.Join(t.TempDir(), "resp.bin")
	if _, err := apiCLI.RegisterSaveGrant(t.Context(), connect.NewRequest(&apiclientv1.RegisterSaveGrantRequest{
		WorkspaceId: wsID, Path: savePath,
	})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("non-app RegisterSaveGrant = %v, want permission_denied", err)
	}

	grantRes, gerr := apiApp.RegisterSaveGrant(t.Context(), connect.NewRequest(&apiclientv1.RegisterSaveGrantRequest{
		WorkspaceId: wsID, Path: savePath,
	}))
	if gerr != nil || grantRes.Msg.GetToken() == "" {
		t.Fatalf("app RegisterSaveGrant = (%v, %v)", grantRes, gerr)
	}

	// Foreign connection cannot spend the grant registered by app connection.
	assertForeignSaveGrantRefused(t, v.sockPath, wsID, grantRes.Msg.GetToken())

	if _, err := apiCLI.ApproveSecretBinding(t.Context(), connect.NewRequest(&apiclientv1.ApproveSecretBindingRequest{
		WorkspaceId: wsID, RootName: workspaceTestMainRoot, EnvironmentName: "dev", VariableName: "t", SecretRef: "r", SecretScope: "workspace",
	})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("non-app ApproveSecretBinding = %v, want permission_denied", err)
	}
}

func assertForeignSaveGrantRefused(t *testing.T, sockPath, wsID, tok string) {
	t.Helper()
	hostApp2, hcApp2 := newTestClient(t, sockPath)
	if _, err := hostApp2.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app2: %v", err)
	}
	apiApp2 := apiclientv1connect.NewApiClientServiceClient(hcApp2, testBaseURL)
	foreignStream, ferr := apiApp2.Send(t.Context(), connect.NewRequest(&apiclientv1.SendRequest{
		WorkspaceId: wsID, SaveGrantToken: tok,
	}))
	if ferr == nil {
		foreignStream.Receive()
		ferr = foreignStream.Err()
		if cerr := foreignStream.Close(); cerr != nil && ferr == nil {
			ferr = cerr
		}
	}
	if connect.CodeOf(ferr) != connect.CodeFailedPrecondition && connect.CodeOf(ferr) != connect.CodeInvalidArgument && connect.CodeOf(ferr) != connect.CodePermissionDenied {
		t.Fatalf("foreign SaveGrantToken Send = %v, want non-ok error", ferr)
	}
}

var _ = errcode.PermissionDenied

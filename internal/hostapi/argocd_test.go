package hostapi

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/proto"

	"github.com/syurodev/fugue/internal/platform/errcode"
	argocdv1 "github.com/syurodev/fugue/pkg/pb/fugue/argocd/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/argocd/v1/argocdv1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	secretsv1 "github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/secrets/v1/secretsv1connect"
	vaultv1 "github.com/syurodev/fugue/pkg/pb/fugue/vault/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/vault/v1/vaultv1connect"
)

const (
	testArgoPassword = "argocd-password-7c1e-correct-horse"
	testArgoSession  = "argocd-session-token-b77d"
)

func TestArgoCDHostAPIDeniesNonAppAndSessionPrincipals(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	t.Run("unauthenticated", func(t *testing.T) {
		t.Parallel()
		_, hc := newTestClient(t, v.sockPath)
		assertAllArgoRPCsDenied(t, argocdv1connect.NewArgoCdServiceClient(hc, testBaseURL))
	})
	t.Run(principalCLI, func(t *testing.T) {
		t.Parallel()
		host, hc := newTestClient(t, v.sockPath)
		if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
			t.Fatalf("Hello cli: %v", err)
		}
		assertAllArgoRPCsDenied(t, argocdv1connect.NewArgoCdServiceClient(hc, testBaseURL))
	})
	t.Run("session", func(t *testing.T) {
		t.Parallel()
		wsID := v.workspaceWithRoot(t, t.TempDir())
		_ = v.readySession(t, "argocd-deny-1", wsID, "")
		_, sessHTTP, err := attachSession(t, v.sockPath, sessionTokens(t, 1)[0])
		if err != nil {
			t.Fatal(err)
		}
		assertAllArgoRPCsDenied(t, argocdv1connect.NewArgoCdServiceClient(sessHTTP, testBaseURL))
	})
}

func assertAllArgoRPCsDenied(t *testing.T, c argocdv1connect.ArgoCdServiceClient) {
	t.Helper()
	ctx := t.Context()
	_, err := c.ListProfiles(ctx, connect.NewRequest(&argocdv1.ListProfilesRequest{}))
	assertDenied(t, "ListProfiles", err)
	_, err = c.GetProfile(ctx, connect.NewRequest(&argocdv1.GetProfileRequest{Id: "x"}))
	assertDenied(t, "GetProfile", err)
	_, err = c.SaveProfile(ctx, connect.NewRequest(&argocdv1.SaveProfileRequest{Profile: &argocdv1.ArgoProfile{}}))
	assertDenied(t, "SaveProfile", err)
	_, err = c.DeleteProfile(ctx, connect.NewRequest(&argocdv1.DeleteProfileRequest{Id: "x"}))
	assertDenied(t, "DeleteProfile", err)
	_, err = c.ProvideSecret(ctx, connect.NewRequest(&argocdv1.ProvideSecretRequest{Id: "x", Secret: []byte("s")}))
	assertDenied(t, "ProvideSecret", err)
	_, err = c.ProbeServer(ctx, connect.NewRequest(&argocdv1.ProbeServerRequest{BaseUrl: "https://argocd.example.com"}))
	assertDenied(t, "ProbeServer", err)
	_, err = c.Connect(ctx, connect.NewRequest(&argocdv1.ConnectRequest{Id: "x"}))
	assertDenied(t, "Connect", err)
	_, err = c.SignOut(ctx, connect.NewRequest(&argocdv1.SignOutRequest{Id: "x"}))
	assertDenied(t, "SignOut", err)
	_, err = c.GetAuthStatus(ctx, connect.NewRequest(&argocdv1.GetAuthStatusRequest{Id: "x"}))
	assertDenied(t, "GetAuthStatus", err)
}

func writeArgoJSON(w http.ResponseWriter, v any) {
	if err := json.NewEncoder(w).Encode(v); err != nil {
		http.Error(w, "encode", http.StatusInternalServerError)
	}
}

func argoTestProfile(name, baseURL string) *argocdv1.ArgoProfile {
	return &argocdv1.ArgoProfile{
		Name: name, BaseUrl: baseURL, AuthMode: argocdv1.ArgoAuthMode_ARGO_AUTH_MODE_LOCAL, EnvLabel: testAPIEnvName,
		Username: "admin", SaveMode: argocdv1.ArgoSaveMode_ARGO_SAVE_MODE_FOREVER,
		ScopeKind: argocdv1.ArgoScopeKind_ARGO_SCOPE_KIND_GLOBAL,
	}
}

// ARGO-E14 over the wire: a secret goes in, only has_secret comes out, the stored
// record is internal, and Connect uses it against a server.
func TestArgoCDHostAPIRoundTripNeverReturnsSecret(t *testing.T) {
	t.Parallel()
	argo := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.URL.Path == "/api/v1/session" && r.Method == http.MethodPost {
			writeArgoJSON(w, map[string]string{"token": testArgoSession})
			return
		}
		writeArgoJSON(w, map[string]bool{"userLoginsDisabled": false})
	}))
	t.Cleanup(argo.Close)
	v := startVendorHost(t, false)
	host, hc := newTestClient(t, v.sockPath)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	c := argocdv1connect.NewArgoCdServiceClient(hc, testBaseURL)
	vc := vaultv1connect.NewVaultServiceClient(hc, testBaseURL)
	_, err := c.SaveProfile(t.Context(), connect.NewRequest(&argocdv1.SaveProfileRequest{Profile: argoTestProfile("early", argo.URL)}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
	if _, setupErr := vc.Setup(t.Context(), connect.NewRequest(&vaultv1.SetupRequest{Passphrase: []byte(testHostVaultPass)})); setupErr != nil {
		t.Fatalf("Setup: %v", setupErr)
	}
	id := assertArgoSaveConnectAndReads(t, c, secretsv1connect.NewSecretServiceClient(hc, testBaseURL), argo.URL)
	assertArgoTypedErrors(t, c, argo.URL, id)
	assertArgoLocked(t, c, vc, id)
}

// assertArgoSaveConnectAndReads saves with a secret, connects, reads every way
// and checks that no response carries a password or a token.
func assertArgoSaveConnectAndReads(t *testing.T, c argocdv1connect.ArgoCdServiceClient, sc secretsv1connect.SecretServiceClient, baseURL string) string {
	t.Helper()
	ctx := t.Context()
	saved, err := c.SaveProfile(ctx, connect.NewRequest(&argocdv1.SaveProfileRequest{
		Profile: argoTestProfile("Company", baseURL), Secret: []byte(testArgoPassword),
	}))
	if err != nil {
		t.Fatalf("SaveProfile: %v", err)
	}
	id := saved.Msg.GetProfile().GetId()
	if id == "" || !saved.Msg.GetProfile().GetHasSecret() || saved.Msg.GetProfile().GetAgentAccess() != argocdv1.ArgoAgentAccess_ARGO_AGENT_ACCESS_READ {
		t.Fatalf("SaveProfile response = %+v", saved.Msg)
	}
	conn, err := c.Connect(ctx, connect.NewRequest(&argocdv1.ConnectRequest{Id: id}))
	if err != nil || conn.Msg.GetStatus().GetState() != argocdv1.ArgoSessionState_ARGO_SESSION_STATE_CONNECTED {
		t.Fatalf("Connect = %+v, %v", conn, err)
	}
	status, err := c.GetAuthStatus(ctx, connect.NewRequest(&argocdv1.GetAuthStatusRequest{Id: id}))
	if err != nil {
		t.Fatal(err)
	}
	probe, err := c.ProbeServer(ctx, connect.NewRequest(&argocdv1.ProbeServerRequest{BaseUrl: baseURL}))
	if err != nil || !probe.Msg.GetLocal() {
		t.Fatalf("ProbeServer = %+v, %v", probe, err)
	}
	list, err := c.ListProfiles(ctx, connect.NewRequest(&argocdv1.ListProfilesRequest{}))
	if err != nil || len(list.Msg.GetProfiles()) != 1 {
		t.Fatalf("ListProfiles = %+v, %v", list, err)
	}
	assertNoArgoSecretOnTheWire(t, saved.Msg, conn.Msg, status.Msg, probe.Msg, list.Msg)
	assertArgoRecordIsInternal(t, sc)
	return id
}

func assertArgoTypedErrors(t *testing.T, c argocdv1connect.ArgoCdServiceClient, baseURL, id string) {
	t.Helper()
	ctx := t.Context()
	_, err := c.GetProfile(ctx, connect.NewRequest(&argocdv1.GetProfileRequest{Id: idMissing}))
	assertConnectCode(t, err, connect.CodeNotFound, errcode.ArgoCDNotFound)
	_, err = c.SaveProfile(ctx, connect.NewRequest(&argocdv1.SaveProfileRequest{Profile: argoTestProfile("Company", baseURL)}))
	assertConnectCode(t, err, connect.CodeAlreadyExists, errcode.ArgoCDNameTaken)
	prodWrite := argoTestProfile("prod-write", baseURL)
	prodWrite.EnvLabel, prodWrite.AgentAccess = "prod", argocdv1.ArgoAgentAccess_ARGO_AGENT_ACCESS_WRITE
	_, err = c.SaveProfile(ctx, connect.NewRequest(&argocdv1.SaveProfileRequest{Profile: prodWrite}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.ArgoCDInvalidProfile)
	sso := argoTestProfile("sso", baseURL)
	sso.AuthMode = argocdv1.ArgoAuthMode_ARGO_AUTH_MODE_SSO_BROWSER
	_, err = c.SaveProfile(ctx, connect.NewRequest(&argocdv1.SaveProfileRequest{Profile: sso}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.ArgoCDModeUnsupported)
	if _, err = c.SignOut(ctx, connect.NewRequest(&argocdv1.SignOutRequest{Id: id})); err != nil {
		t.Fatal(err)
	}
}

func assertArgoLocked(t *testing.T, c argocdv1connect.ArgoCdServiceClient, vc vaultv1connect.VaultServiceClient, id string) {
	t.Helper()
	ctx := t.Context()
	if _, err := vc.Lock(ctx, connect.NewRequest(&vaultv1.LockRequest{})); err != nil {
		t.Fatalf("Lock: %v", err)
	}
	locked, err := c.ListProfiles(ctx, connect.NewRequest(&argocdv1.ListProfilesRequest{}))
	if err != nil || !locked.Msg.GetDetailsWithheld() || len(locked.Msg.GetProfiles()) != 1 {
		t.Fatalf("locked ListProfiles = %+v, %v", locked, err)
	}
	want := &argocdv1.ArgoProfile{
		Id: id, Name: "Company", EnvLabel: testAPIEnvName, ScopeKind: argocdv1.ArgoScopeKind_ARGO_SCOPE_KIND_GLOBAL,
	}
	if got := locked.Msg.GetProfiles()[0]; !proto.Equal(got, want) {
		t.Fatalf("locked entry = %+v, want only id, name, label, group and scope", got)
	}
	_, err = c.Connect(ctx, connect.NewRequest(&argocdv1.ConnectRequest{Id: id}))
	assertConnectCode(t, err, connect.CodeFailedPrecondition, errcode.FailedPrecondition)
}

func assertNoArgoSecretOnTheWire(t *testing.T, msgs ...proto.Message) {
	t.Helper()
	for _, m := range msgs {
		raw, err := proto.Marshal(m)
		if err != nil || bytes.Contains(raw, []byte(testArgoPassword)) || bytes.Contains(raw, []byte(testArgoSession)) {
			t.Fatalf("a response carries a secret: %v", err)
		}
	}
}

// assertArgoRecordIsInternal checks that the stored password is absent from the
// Secrets screen.
func assertArgoRecordIsInternal(t *testing.T, sc secretsv1connect.SecretServiceClient) {
	t.Helper()
	stored, err := sc.ListSecrets(t.Context(), connect.NewRequest(&secretsv1.ListSecretsRequest{}))
	if err != nil || len(stored.Msg.GetSecrets()) != 0 {
		t.Fatalf("ListSecrets shows an ArgoCD record: %+v, %v", stored, err)
	}
}

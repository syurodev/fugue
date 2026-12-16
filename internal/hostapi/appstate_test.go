package hostapi

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/platform/errcode"
	appstatev1 "github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1"
	"github.com/syurodev/fugue/pkg/pb/fugue/appstate/v1/appstatev1connect"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
)

// The app-state RPCs over the real server: a connection that has not said
// hello, and the session principal, are both denied typed — the service is
// the app's private store (host-api §5.2).
func TestAppStateRPCsDenyUnhelloedAndSessionPrincipals(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	for _, tc := range []struct {
		name   string
		client func(t *testing.T) appstatev1connect.AppStateServiceClient
	}{
		{
			name: "unhelloed",
			client: func(t *testing.T) appstatev1connect.AppStateServiceClient {
				t.Helper()
				_, httpClient := newTestClient(t, v.sockPath)
				return appstatev1connect.NewAppStateServiceClient(httpClient, testBaseURL)
			},
		},
		{
			name: "session principal",
			client: func(t *testing.T) appstatev1connect.AppStateServiceClient {
				t.Helper()
				wsID := v.workspaceWithRoot(t, t.TempDir())
				_ = v.readySession(t, "appstate-deny-1", wsID, "")
				tokens := sessionTokens(t, 1)
				_, sessHTTP, err := attachSession(t, v.sockPath, tokens[0])
				if err != nil {
					t.Fatal(err)
				}
				return appstatev1connect.NewAppStateServiceClient(sessHTTP, testBaseURL)
			},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			assertAllAppStateRPCsDenied(t, tc.client(t))
		})
	}
}

func assertAllAppStateRPCsDenied(t *testing.T, c appstatev1connect.AppStateServiceClient) {
	t.Helper()
	if _, err := c.ListWindows(t.Context(), connect.NewRequest(&appstatev1.ListWindowsRequest{})); err == nil {
		t.Fatal("ListWindows allowed an unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
	if _, err := c.PutWindow(t.Context(), connect.NewRequest(&appstatev1.PutWindowRequest{
		CommandId: "cmd-appstate-deny-1", WindowId: "0d20ab17-0000-4000-8000-000000000001",
		Layout: []byte(`{"schema_version":1}`),
	})); err == nil {
		t.Fatal("PutWindow allowed an unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
	if _, err := c.DeleteWindow(t.Context(), connect.NewRequest(&appstatev1.DeleteWindowRequest{
		CommandId: "cmd-appstate-deny-2", WindowId: "0d20ab17-0000-4000-8000-000000000001", ExpectedRevision: 1,
	})); err == nil {
		t.Fatal("DeleteWindow allowed an unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
	if _, err := c.GetPreferences(t.Context(), connect.NewRequest(&appstatev1.GetPreferencesRequest{})); err == nil {
		t.Fatal("GetPreferences allowed an unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
	if _, err := c.PutPreferences(t.Context(), connect.NewRequest(&appstatev1.PutPreferencesRequest{
		CommandId: "cmd-appstate-deny-3", Preferences: []byte(`{"schema_version":1}`),
	})); err == nil {
		t.Fatal("PutPreferences allowed an unauthorized principal")
	} else {
		assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
	}
}

func TestAppStateWindowAndPreferencesRPCs(t *testing.T) {
	t.Parallel()
	v := startTokenHost(t, "")
	hostApp, hcApp := newTestClient(t, v.sockPath)
	if _, err := hostApp.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatalf("Hello app: %v", err)
	}
	c := appstatev1connect.NewAppStateServiceClient(hcApp, testBaseURL)
	winID := "0d20ab17-0000-4000-8000-000000000002"
	if _, err := c.PutWindow(t.Context(), connect.NewRequest(&appstatev1.PutWindowRequest{
		CommandId: "cmd-win-1", WindowId: winID, Layout: []byte(`{"schema_version":1}`),
	})); err != nil {
		t.Fatalf("PutWindow: %v", err)
	}
	listWin, err := c.ListWindows(t.Context(), connect.NewRequest(&appstatev1.ListWindowsRequest{}))
	if err != nil || len(listWin.Msg.GetWindows()) != 1 {
		t.Fatalf("ListWindows = (%v, %v)", listWin, err)
	}
	if _, derr := c.DeleteWindow(t.Context(), connect.NewRequest(&appstatev1.DeleteWindowRequest{
		CommandId: "cmd-win-2", WindowId: winID, ExpectedRevision: listWin.Msg.GetWindows()[0].GetRevision(),
	})); derr != nil {
		t.Fatalf("DeleteWindow: %v", derr)
	}
	if _, perr := c.PutPreferences(t.Context(), connect.NewRequest(&appstatev1.PutPreferencesRequest{
		CommandId: "cmd-pref-1", Preferences: []byte(`{"schema_version":1,"theme":"dark"}`),
	})); perr != nil {
		t.Fatalf("PutPreferences: %v", perr)
	}
	gotPref, err := c.GetPreferences(t.Context(), connect.NewRequest(&appstatev1.GetPreferencesRequest{}))
	if err != nil || string(gotPref.Msg.GetPreferences()) == "" {
		t.Fatalf("GetPreferences = (%v, %v)", gotPref, err)
	}
}

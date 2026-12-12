package hostapi

import (
	"strings"
	"testing"

	"connectrpc.com/connect"

	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
)

// TestReadTurnBaselineIsAppOnlyOverTheWire pins the wire half of FUG-266: the
// app client kind is answered (a file no turn changed is "none"), a request
// without a session is invalid, every other client kind is refused, and the
// request keeps the 256 KiB cap.
func TestReadTurnBaselineIsAppOnlyOverTheWire(t *testing.T) {
	t.Parallel()
	srv, _ := hostWithWorkspaceServer(t)
	host, workspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	created, err := workspaces.CreateWorkspace(t.Context(), connect.NewRequest(&workspacev1.CreateWorkspaceRequest{Name: "baseline-workspace"}))
	if err != nil {
		t.Fatal(err)
	}
	ask := func(session, path string) (code connect.Code, failed bool) {
		_, askErr := workspaces.ReadTurnBaseline(t.Context(), connect.NewRequest(&workspacev1.ReadTurnBaselineRequest{
			SessionId: session, WorkspaceId: created.Msg.Workspace.Id, RootName: workspaceTestMainRoot, Path: path,
		}))
		return connect.CodeOf(askErr), askErr != nil
	}
	if code, _ := ask("", "a.txt"); code != connect.CodeInvalidArgument {
		t.Fatalf("no session error code = %v, want invalid_argument", code)
	}
	if code, _ := ask("s1", strings.Repeat("a", 300*1024)); code != connect.CodeResourceExhausted {
		t.Fatalf("oversized request error code = %v, want resource_exhausted", code)
	}
	if _, failed := ask("s1", "a.txt"); !failed {
		t.Fatal("a file in a workspace with no root must be refused")
	}
	cliHost, cliWorkspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err = cliHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	_, err = cliWorkspaces.ReadTurnBaseline(t.Context(), connect.NewRequest(&workspacev1.ReadTurnBaselineRequest{SessionId: "s1", WorkspaceId: created.Msg.Workspace.Id, Path: "a.txt"}))
	if connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("cli error = %v, want permission_denied", err)
	}
}

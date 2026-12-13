package hostapi

import (
	"errors"
	"strings"
	"testing"

	"connectrpc.com/connect"
	"google.golang.org/protobuf/types/known/structpb"

	"github.com/syurodev/fugue/internal/platform/errcode"
	hostv1 "github.com/syurodev/fugue/pkg/pb/fugue/host/v1"
	workspacev1 "github.com/syurodev/fugue/pkg/pb/fugue/workspace/v1"
)

// versionedError is an error that carries a content version, as the app's
// FileChangedError does.
type versionedError struct {
	cause   *errcode.Error
	version string
}

func (e *versionedError) Error() string          { return e.cause.Error() }
func (e *versionedError) Unwrap() error          { return e.cause }
func (e *versionedError) CurrentVersion() string { return e.version }

// TestFileChangedCarriesTheCurrentVersionInTheErrorDetail pins the wire half of
// workspace.file_changed: the editor reads the version from the typed detail.
func TestFileChangedCarriesTheCurrentVersionInTheErrorDetail(t *testing.T) {
	t.Parallel()
	err := toConnectError(t.Context(), nil, &versionedError{
		cause: errcode.New(errcode.WorkspaceFileChanged, "the file changed on disk since it was read"), version: "abc123",
	})
	var cerr *connect.Error
	if !errors.As(err, &cerr) || cerr.Code() != connect.CodeFailedPrecondition {
		t.Fatalf("error = %v, want a connect error with failed_precondition", err)
	}
	var detail *hostv1.ErrorDetail
	for _, d := range cerr.Details() {
		msg, valueErr := d.Value()
		if valueErr != nil {
			t.Fatal(valueErr)
		}
		if typed, ok := msg.(*hostv1.ErrorDetail); ok {
			detail = typed
		}
	}
	if detail == nil || detail.Code != string(errcode.WorkspaceFileChanged) || detail.CurrentVersion != "abc123" {
		t.Fatalf("detail = %+v, want code %s and version abc123", detail, errcode.WorkspaceFileChanged)
	}
}

// TestOnlyTheEditorCallsMayUseTheLargerRequestCap pins that raising the service
// read cap for a saved buffer did not widen PatchWorkspaceConfig or any other
// method: an oversized one is refused before it reaches the host, while a
// buffer-sized WriteWorkspaceFile is not refused by the cap.
func TestOnlyTheEditorCallsMayUseTheLargerRequestCap(t *testing.T) {
	t.Parallel()
	srv, _ := hostWithWorkspaceServer(t)
	host, workspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	big := structpb.NewStringValue(strings.Repeat("x", 300*1024))
	_, err := workspaces.PatchWorkspaceConfig(t.Context(), connect.NewRequest(&workspacev1.PatchWorkspaceConfigRequest{
		CommandId: "c1", WorkspaceId: "w", ExpectedHash: "h",
		Patches: []*workspacev1.ConfigPatch{{DottedKey: "name", Op: workspacev1.ConfigPatchOp_CONFIG_PATCH_OP_SET, Value: big}},
	}))
	if connect.CodeOf(err) != connect.CodeResourceExhausted {
		t.Fatalf("oversized PatchWorkspaceConfig error = %v, want resource_exhausted", err)
	}
	_, err = workspaces.WriteWorkspaceFile(t.Context(), connect.NewRequest(&workspacev1.WriteWorkspaceFileRequest{
		CommandId: "c2", WorkspaceId: "w", RootName: workspaceTestMainRoot, Path: "a.txt", BaseVersion: "v", Content: strings.Repeat("x", 1<<20),
	}))
	if connect.CodeOf(err) == connect.CodeResourceExhausted {
		t.Fatalf("a 1 MiB WriteWorkspaceFile was refused by the cap: %v", err)
	}
}

// TestFindWorkspaceFilesIsAppOnlyOverTheWire pins the wire half of FUG-267:
// the app client kind gets an answer (an empty list for a workspace with no
// root file), every other client kind is refused.
func TestFindWorkspaceFilesIsAppOnlyOverTheWire(t *testing.T) {
	t.Parallel()
	srv, _ := hostWithWorkspaceServer(t)
	host, workspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	created, err := workspaces.CreateWorkspace(t.Context(), connect.NewRequest(&workspacev1.CreateWorkspaceRequest{Name: "find-workspace"}))
	if err != nil {
		t.Fatal(err)
	}
	res, err := workspaces.FindWorkspaceFiles(t.Context(), connect.NewRequest(&workspacev1.FindWorkspaceFilesRequest{WorkspaceId: created.Msg.Workspace.Id, Query: "a", Limit: 5}))
	if err != nil || len(res.Msg.Files) != 0 || res.Msg.Truncated {
		t.Fatalf("app find = (%+v, %v)", res, err)
	}
	if _, err = workspaces.FindWorkspaceFiles(t.Context(), connect.NewRequest(&workspacev1.FindWorkspaceFilesRequest{WorkspaceId: created.Msg.Workspace.Id, Limit: -1})); connect.CodeOf(err) != connect.CodeInvalidArgument {
		t.Fatalf("negative limit error = %v, want invalid_argument", err)
	}
	cliHost, cliWorkspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err = cliHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	if _, err = cliWorkspaces.FindWorkspaceFiles(t.Context(), connect.NewRequest(&workspacev1.FindWorkspaceFilesRequest{WorkspaceId: created.Msg.Workspace.Id, Query: "a"})); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("cli find error = %v, want permission_denied", err)
	}
}

// TestCreateWorkspaceFileOverTheWire pins the wire half of FUG-293: the app
// client kind reaches the host (a workspace with no root answers with a typed
// refusal, not a crash), every other client kind is refused, and a file that
// exists is AlreadyExists with its public code.
func TestCreateWorkspaceFileOverTheWire(t *testing.T) {
	t.Parallel()
	srv, _ := hostWithWorkspaceServer(t)
	host, workspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err := host.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_APP, "v1")); err != nil {
		t.Fatal(err)
	}
	created, err := workspaces.CreateWorkspace(t.Context(), connect.NewRequest(&workspacev1.CreateWorkspaceRequest{Name: "create-file"}))
	if err != nil {
		t.Fatal(err)
	}
	req := &workspacev1.CreateWorkspaceFileRequest{WorkspaceId: created.Msg.Workspace.Id, Path: "queries/a.sql", Content: "SELECT 1;"}
	if _, err = workspaces.CreateWorkspaceFile(t.Context(), connect.NewRequest(req)); err == nil || connect.CodeOf(err) == connect.CodeInternal {
		t.Fatalf("app create in a workspace with no root = %v, want a typed refusal", err)
	}
	cliHost, cliWorkspaces := workspaceSocketClients(t, srv.cfg.Socket.Path)
	if _, err = cliHost.Hello(t.Context(), helloRequest(hostv1.ClientKind_CLIENT_KIND_CLI, "v1")); err != nil {
		t.Fatal(err)
	}
	if _, err = cliWorkspaces.CreateWorkspaceFile(t.Context(), connect.NewRequest(req)); connect.CodeOf(err) != connect.CodePermissionDenied {
		t.Fatalf("cli create error = %v, want permission_denied", err)
	}
	exists := toConnectError(t.Context(), nil, errcode.New(errcode.WorkspaceFileExists, "something already exists at the path"))
	if connect.CodeOf(exists) != connect.CodeAlreadyExists {
		t.Fatalf("file_exists maps to %v, want already_exists", connect.CodeOf(exists))
	}
}

package hostapi

import (
	"testing"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

func listTree(t *testing.T, v *vendorHost, req *vendorsv1.ListSessionTreeRequest) *vendorsv1.ListSessionTreeResponse {
	t.Helper()
	res, err := v.vendors.ListSessionTree(t.Context(), connect.NewRequest(req))
	if err != nil {
		t.Fatalf("ListSessionTree: %v", err)
	}
	return res.Msg
}

func TestListSessionTreeReadsStatusTitleAndLineFromTheHost(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	started := v.start(t, "tree-1", wsID)

	tree := listTree(t, v, &vendorsv1.ListSessionTreeRequest{WorkspaceId: wsID})
	if len(tree.Open) != 1 || tree.ClosedCount != 0 || tree.Sequence == 0 {
		t.Fatalf("tree = %+v, want one open row, no fold and a sequence", tree)
	}
	node := tree.Open[0]
	if node.Kind != vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_SESSION || node.Level != 1 || node.Key != "s:"+started.SessionId {
		t.Fatalf("node = %+v, want a level 1 lone session keyed s:%s", node, started.SessionId)
	}
	assertReadyRow(t, node.GetSession(), started.SessionId)
}

func assertReadyRow(t *testing.T, row *vendorsv1.SessionRow, sessionID string) {
	t.Helper()
	if row.GetSessionId() != sessionID || row.GetTitle() != "Claude · "+workspaceTestMainRoot {
		t.Fatalf("row = %+v, want session %s titled from the vendor and root", row, sessionID)
	}
	if row.Status != vendorsv1.SessionStatus_SESSION_STATUS_READY || row.RowState != vendorsv1.SessionRowState_SESSION_ROW_STATE_READY || row.Closed {
		t.Fatalf("row state = %v / %v closed=%v, want ready", row.Status, row.RowState, row.Closed)
	}
	if row.StatusLine != "ready · now" {
		t.Fatalf("status line = %q, want %q", row.StatusLine, "ready · now")
	}
}

func TestListSessionTreeFoldsAClosedSessionAndScopesByWorkspace(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	wsID := v.workspaceWithRoot(t, t.TempDir())
	started := v.start(t, "tree-fold-1", wsID)
	closed, err := v.vendors.CloseSession(t.Context(), connect.NewRequest(&vendorsv1.CloseSessionRequest{CommandId: "tree-close", SessionId: started.SessionId}))
	if err != nil || closed.Msg.Status != vendorsv1.OperationStatus_OPERATION_STATUS_DONE {
		t.Fatalf("close = %v, %v", closed, err)
	}

	folded := listTree(t, v, &vendorsv1.ListSessionTreeRequest{WorkspaceId: wsID, ClosedExpanded: true})
	if len(folded.Open) != 0 || folded.ClosedCount != 1 || len(folded.Closed) != 1 || !folded.Closed[0].Closed {
		t.Fatalf("after close = %+v, want the session folded under Closed", folded)
	}
	hidden := listTree(t, v, &vendorsv1.ListSessionTreeRequest{WorkspaceId: wsID})
	if hidden.ClosedCount != 1 || len(hidden.Closed) != 0 {
		t.Fatalf("collapsed fold = %+v, want a count and no rows", hidden)
	}
	other := listTree(t, v, &vendorsv1.ListSessionTreeRequest{WorkspaceId: "another-workspace"})
	if len(other.Open) != 0 || other.ClosedCount != 0 {
		t.Fatalf("another workspace = %+v, want an empty tree", other)
	}
}

func TestListSessionTreeRequiresAWorkspace(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	_, err := v.vendors.ListSessionTree(t.Context(), connect.NewRequest(&vendorsv1.ListSessionTreeRequest{}))
	assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
}

func TestListSessionTreeDeniesNonLocalPrincipals(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	v.srv.mu.Lock()
	for _, st := range v.srv.conns {
		st.mu.Lock()
		st.kind = app.ClientKind("session")
		st.mu.Unlock()
	}
	v.srv.mu.Unlock()
	_, err := v.vendors.ListSessionTree(t.Context(), connect.NewRequest(&vendorsv1.ListSessionTreeRequest{WorkspaceId: "ws"}))
	assertConnectCode(t, err, connect.CodePermissionDenied, errcode.PermissionDenied)
}

package hostapi

import (
	"strings"
	"sync/atomic"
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

func TestListSessionTreeRefusesOversizedInput(t *testing.T) {
	t.Parallel()
	v := startVendorHost(t, true)
	ids := func(n int) []string {
		out := make([]string, n)
		for i := range out {
			out[i] = "s"
		}
		return out
	}
	tests := []struct {
		name string
		req  *vendorsv1.ListSessionTreeRequest
	}{
		{"pinned ids", &vendorsv1.ListSessionTreeRequest{WorkspaceId: "ws", PinnedSessionIds: ids(sessionTreeMaxIDs + 1)}},
		{"seen ids", &vendorsv1.ListSessionTreeRequest{WorkspaceId: "ws", SeenSessionIds: ids(sessionTreeMaxIDs + 1)}},
		{"query", &vendorsv1.ListSessionTreeRequest{WorkspaceId: "ws", Query: strings.Repeat("q", sessionTreeMaxQueryBytes+1)}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			t.Parallel()
			_, err := v.vendors.ListSessionTree(t.Context(), connect.NewRequest(tt.req))
			assertConnectCode(t, err, connect.CodeInvalidArgument, errcode.InvalidArgument)
		})
	}
	atCap := &vendorsv1.ListSessionTreeRequest{
		WorkspaceId: "ws", PinnedSessionIds: ids(sessionTreeMaxIDs), SeenSessionIds: ids(sessionTreeMaxIDs),
		Query: strings.Repeat("q", sessionTreeMaxQueryBytes),
	}
	listTree(t, v, atCap)
}

func TestListSessionTreeShowsAPendingRequestAsNeedsApproval(t *testing.T) {
	t.Parallel()
	var ran atomic.Bool
	v, toolName := newDrainConfirmHost(t, &ran)
	// The session tool call stays pending on its confirmation: a real request in
	// the interaction service, bound to the session the token belongs to.
	startPendingToolCall(t, v, toolName)

	listed, err := v.vendors.ListSessions(t.Context(), connect.NewRequest(&vendorsv1.ListSessionsRequest{}))
	if err != nil || len(listed.Msg.Sessions) != 1 {
		t.Fatalf("ListSessions = %v, %v, want one session", listed, err)
	}
	session := listed.Msg.Sessions[0]

	tree := listTree(t, v, &vendorsv1.ListSessionTreeRequest{WorkspaceId: session.WorkspaceId})
	if len(tree.Open) != 1 {
		t.Fatalf("tree = %+v, want one open row", tree)
	}
	row := tree.Open[0].GetSession()
	if row.SessionId != session.SessionId || row.Status != vendorsv1.SessionStatus_SESSION_STATUS_NEEDS_APPROVAL ||
		row.StatusDetail != "1 request" || row.PendingCount != 1 || row.StatusLine != "needs you · 1 request" {
		t.Fatalf("row = %+v, want needs_approval, \"1 request\", 1 pending, \"needs you · 1 request\"", row)
	}
	if tree.InteractionSequence == 0 {
		t.Fatal("the tree carries no interaction sequence")
	}
}

package hostapi

import (
	"context"

	"connectrpc.com/connect"

	"github.com/syurodev/fugue/internal/app"
	"github.com/syurodev/fugue/internal/platform/errcode"
	vendorsv1 "github.com/syurodev/fugue/pkg/pb/fugue/vendors/v1"
)

// sessionTreeProvider is the runtime that reads a workspace's sidebar tree; it
// needs the vendor sessions and the pending interactions together.
type sessionTreeProvider interface {
	ListSessionTree(ctx context.Context, principal string, q *app.SessionTreeQuery) (app.SessionTreeView, error)
}

// Input caps of ListSessionTree: the lists are the ids a client pins or has
// opened, far fewer than a sidebar shows, and the query is a typed filter.
const (
	sessionTreeMaxIDs        = 256
	sessionTreeMaxQueryBytes = 256
)

func (h *vendorHandler) ListSessionTree(ctx context.Context, req *connect.Request[vendorsv1.ListSessionTreeRequest]) (*connect.Response[vendorsv1.ListSessionTreeResponse], error) {
	principal, authErr := localSessionPrincipal(ctx, h.backend, "vendor sessions")
	if authErr != nil {
		return nil, authErr
	}
	provider, ok := h.backend.(sessionTreeProvider)
	if !ok {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.Unavailable, "the session tree is unavailable"))
	}
	m := req.Msg
	if len(m.PinnedSessionIds) > sessionTreeMaxIDs || len(m.SeenSessionIds) > sessionTreeMaxIDs || len(m.Query) > sessionTreeMaxQueryBytes {
		return nil, toConnectError(ctx, h.backend, errcode.New(errcode.InvalidArgument, "the session tree request is over its limits"))
	}
	view, err := provider.ListSessionTree(ctx, principal, &app.SessionTreeQuery{
		WorkspaceID: m.WorkspaceId, Query: m.Query, Filtering: m.Filtering,
		Pinned: m.PinnedSessionIds, Seen: m.SeenSessionIds,
		ClosedExpanded: m.ClosedExpanded, ClosedPages: int(min(m.ClosedPages, 1<<20)),
	})
	if err != nil {
		return nil, toConnectError(ctx, h.backend, err)
	}
	out := &vendorsv1.ListSessionTreeResponse{
		Open: protoTreeNodes(view.Open), ClosedCount: clampUint32(view.ClosedCount),
		ClosedRemaining: clampUint32(view.ClosedRemaining), Sequence: view.Sequence, InteractionSequence: view.InteractionSequence,
	}
	for i := range view.Closed {
		out.Closed = append(out.Closed, protoSessionRow(&view.Closed[i]))
	}
	return connect.NewResponse(out), nil
}

func clampUint32(n int) uint32 {
	if n < 0 {
		return 0
	}
	return uint32(min(n, 1<<31))
}

func protoTreeNodes(nodes []app.SessionTreeNode) []*vendorsv1.SessionTreeNode {
	out := make([]*vendorsv1.SessionTreeNode, 0, len(nodes))
	for i := range nodes {
		n := &nodes[i]
		node := &vendorsv1.SessionTreeNode{
			Key: n.Key, Kind: protoNodeKind(n.Kind), Level: clampUint32(n.Level), Branch: n.Branch, WorktreeFolder: n.WorktreeFolder,
			Children: protoTreeNodes(n.Children), MemberCount: clampUint32(n.MemberCount), SessionCount: clampUint32(n.SessionCount),
		}
		if n.Combined != "" {
			node.Combined = protoRowState(n.Combined)
		}
		if n.Session != nil {
			node.Session = protoSessionRow(n.Session)
		}
		out = append(out, node)
	}
	return out
}

func protoSessionRow(r *app.SessionRow) *vendorsv1.SessionRow {
	return &vendorsv1.SessionRow{
		SessionId: r.SessionID, WorkspaceId: r.WorkspaceID, Title: r.Title, Vendor: protoVendor(r.Vendor), Model: r.Model,
		Status: protoSessionStatus(r.Status), StatusDetail: r.StatusDetail, PendingCount: clampUint32(r.PendingCount),
		Closed: r.Closed, ClosedByError: r.ClosedByError, RowState: protoRowState(r.RowState), StatusLine: r.StatusLine,
		UpdatedAt: r.UpdatedAt, TeamId: r.TeamID, LeadSessionId: r.LeadSessionID, RoleName: r.RoleName,
		Branch: r.Branch, WorktreePath: r.WorktreePath,
	}
}

func protoNodeKind(k app.SessionTreeNodeKind) vendorsv1.SessionTreeNodeKind {
	switch k {
	case app.SessionNodeBranch:
		return vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_BRANCH
	case app.SessionNodeLead:
		return vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_LEAD
	case app.SessionNodeMember:
		return vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_MEMBER
	case app.SessionNodeSession:
		return vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_SESSION
	default:
		return vendorsv1.SessionTreeNodeKind_SESSION_TREE_NODE_KIND_UNSPECIFIED
	}
}

func protoSessionStatus(s app.SessionStatus) vendorsv1.SessionStatus {
	switch s {
	case app.SessionStatusReady:
		return vendorsv1.SessionStatus_SESSION_STATUS_READY
	case app.SessionStatusRunning:
		return vendorsv1.SessionStatus_SESSION_STATUS_RUNNING
	case app.SessionStatusNeedsApproval:
		return vendorsv1.SessionStatus_SESSION_STATUS_NEEDS_APPROVAL
	case app.SessionStatusWaiting:
		return vendorsv1.SessionStatus_SESSION_STATUS_WAITING
	case app.SessionStatusFailed:
		return vendorsv1.SessionStatus_SESSION_STATUS_FAILED
	default:
		return vendorsv1.SessionStatus_SESSION_STATUS_UNSPECIFIED
	}
}

func protoRowState(s app.SessionRowState) vendorsv1.SessionRowState {
	switch s {
	case app.SessionRowStateReady:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_READY
	case app.SessionRowStateRunning:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_RUNNING
	case app.SessionRowStateNeedsApproval:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_NEEDS_APPROVAL
	case app.SessionRowStateWaiting:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_WAITING
	case app.SessionRowStateFailed:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_FAILED
	case app.SessionRowStateClosed:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_CLOSED
	default:
		return vendorsv1.SessionRowState_SESSION_ROW_STATE_UNSPECIFIED
	}
}

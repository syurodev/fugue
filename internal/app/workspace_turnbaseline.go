package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// ReadTurnBaseline serves the ReadTurnBaseline Host API RPC (FUG-266, file
// editor §4.4): the content a file had when the agent turn that last changed it
// started, from the copy the host took out of its turn-start snapshot. App only.
// The path is confined to the named root like a read; a file no turn of the
// session changed, or a host without turn snapshots, answers "none". The content
// is never logged.
func (rt *HostRuntime) ReadTurnBaseline(ctx context.Context, principal, sessionID, workspaceID, rootName, path string) (*TurnBaselineView, error) {
	if err := authorizeWorkspaceFileRead(principal); err != nil {
		return nil, err
	}
	if sessionID == "" {
		return nil, errcode.New(errcode.InvalidArgument, "session_id is required")
	}
	abs, err := rt.workspaces.domain.ResolvePath(ctx, workspaceID, rootName, path)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	if rt.vendors == nil || rt.vendors.sessions == nil {
		return &TurnBaselineView{Status: TurnBaselineNone}, nil
	}
	view := rt.vendors.sessions.TurnBaseline(sessionID, abs)
	return &view, nil
}

package workitems

import "context"

// WorkspaceRootChecker validates that a named root belongs to a workspace
// before SetRoots persists any change.
type WorkspaceRootChecker interface {
	HasRoot(ctx context.Context, workspaceID, rootName string) (bool, error)
}

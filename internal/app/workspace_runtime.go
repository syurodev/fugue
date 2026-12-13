package app

import (
	"context"
)

// CreateWorkspace serves the CreateWorkspace Host API RPC.
func (rt *HostRuntime) CreateWorkspace(ctx context.Context, principal, name string) (*WorkspaceView, error) {
	return rt.workspaces.Create(ctx, principal, name)
}

// ListWorkspaces serves the ListWorkspaces Host API RPC.
func (rt *HostRuntime) ListWorkspaces(ctx context.Context, principal string) ([]*WorkspaceView, error) {
	return rt.workspaces.List(ctx, principal)
}

// GetWorkspace serves the GetWorkspace Host API RPC.
func (rt *HostRuntime) GetWorkspace(ctx context.Context, principal, id string) (*WorkspaceView, []byte, error) {
	return rt.workspaces.Get(ctx, principal, id)
}

// GetEffectiveWorkspaceConfig serves the GetEffectiveConfig Host API RPC.
func (rt *HostRuntime) GetEffectiveWorkspaceConfig(ctx context.Context, principal, id string) (EffectiveWorkspaceConfig, *WorkspaceView, error) {
	return rt.workspaces.Effective(ctx, principal, id)
}

// ValidateWorkspaceConfig serves the ValidateConfig Host API RPC.
func (rt *HostRuntime) ValidateWorkspaceConfig(ctx context.Context, principal string, raw []byte) (WorkspaceConfigIssue, error) {
	return rt.workspaces.Validate(ctx, principal, raw)
}

// UpdateWorkspaceConfig serves the UpdateWorkspaceConfig Host API RPC.
func (rt *HostRuntime) UpdateWorkspaceConfig(ctx context.Context, principal, id string, raw []byte, hash string) (*WorkspaceView, error) {
	return rt.workspaces.Update(ctx, principal, id, raw, hash)
}

// ConfirmWorkspaceConfig serves the ConfirmWorkspaceConfig Host API RPC.
func (rt *HostRuntime) ConfirmWorkspaceConfig(ctx context.Context, principal, id, hash string) (*WorkspaceView, error) {
	return rt.workspaces.Confirm(ctx, principal, id, hash)
}

// RejectWorkspaceConfig serves the RejectWorkspaceConfig Host API RPC.
func (rt *HostRuntime) RejectWorkspaceConfig(ctx context.Context, principal, id, hash string) (*WorkspaceView, error) {
	return rt.workspaces.Reject(ctx, principal, id, hash)
}

// AddWorkspaceRoot serves the AddRoot Host API RPC.
func (rt *HostRuntime) AddWorkspaceRoot(ctx context.Context, principal, id, name, path, access, hash string) (*WorkspaceView, error) {
	return rt.workspaces.AddRoot(ctx, principal, id, name, path, access, hash)
}

// RemoveWorkspaceRoot serves the RemoveRoot Host API RPC.
func (rt *HostRuntime) RemoveWorkspaceRoot(ctx context.Context, principal, id, name, hash string) (*WorkspaceView, error) {
	return rt.workspaces.RemoveRoot(ctx, principal, id, name, hash)
}

// UpdateWorkspaceRoot serves the UpdateRoot Host API RPC.
func (rt *HostRuntime) UpdateWorkspaceRoot(ctx context.Context, principal, id, name, newName, path, access, hash string) (*WorkspaceView, error) {
	return rt.workspaces.UpdateRoot(ctx, principal, id, name, newName, path, access, hash)
}

// DeleteWorkspace serves the DeleteWorkspace Host API RPC.
func (rt *HostRuntime) DeleteWorkspace(ctx context.Context, principal, id, hash, confirmName string) error {
	return rt.workspaces.Delete(ctx, principal, id, hash, confirmName)
}

// ReadWorkspaceFile serves the ReadWorkspaceFile Host API RPC (F10.4e).
func (rt *HostRuntime) ReadWorkspaceFile(ctx context.Context, principal, id, rootName, path string, startLine, endLine int64) (*WorkspaceFileView, error) {
	return rt.workspaces.ReadFile(ctx, principal, id, rootName, path, startLine, endLine)
}

// ListWorkspaceDir serves the ListWorkspaceDir Host API RPC (F10.4e).
func (rt *HostRuntime) ListWorkspaceDir(ctx context.Context, principal, id, rootName, path string) ([]WorkspaceDirEntryView, error) {
	return rt.workspaces.ListDir(ctx, principal, id, rootName, path)
}

// ReadLocalFile serves the ReadLocalFile Host API RPC (FUG-261).
func (rt *HostRuntime) ReadLocalFile(ctx context.Context, principal, id, rootName, path string, startLine, endLine int64) (*WorkspaceLocalFileView, error) {
	return rt.workspaces.ReadLocalFile(ctx, principal, id, rootName, path, startLine, endLine)
}

// ReadLocalImage serves the ReadLocalImage Host API RPC (FUG-156).
func (rt *HostRuntime) ReadLocalImage(ctx context.Context, principal, id, rootName, path string) (*WorkspaceImageView, error) {
	return rt.workspaces.ReadLocalImage(ctx, principal, id, rootName, path)
}

// WriteWorkspaceFile serves the WriteWorkspaceFile Host API RPC (FUG-264).
func (rt *HostRuntime) WriteWorkspaceFile(ctx context.Context, cmd *WriteWorkspaceFileCommand) (*WorkspaceFileStamp, error) {
	return rt.workspaces.WriteFile(ctx, cmd)
}

// CreateWorkspaceFile serves the CreateWorkspaceFile Host API RPC (FUG-293).
func (rt *HostRuntime) CreateWorkspaceFile(ctx context.Context, cmd *CreateWorkspaceFileCommand) (*WorkspaceFileStamp, error) {
	return rt.workspaces.CreateFile(ctx, cmd)
}

// SetOpenFiles serves the SetOpenFiles Host API RPC (FUG-264).
func (rt *HostRuntime) SetOpenFiles(ctx context.Context, principal, connID, windowID string, files []OpenFileRef) (int, error) {
	return rt.workspaces.SetOpenFiles(ctx, principal, connID, windowID, files)
}

// FindWorkspaceFiles serves the FindWorkspaceFiles Host API RPC (FUG-267).
func (rt *HostRuntime) FindWorkspaceFiles(ctx context.Context, principal, id, query string, limit int) (*WorkspaceFindView, error) {
	return rt.workspaces.FindFiles(ctx, principal, id, query, limit)
}

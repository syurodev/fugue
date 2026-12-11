package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// WorkspaceLocalFileView is the app boundary shape of one local file read
// (host-api §5.4, FUG-261). Neither the content nor the path reaches logs,
// errors or audit metadata.
type WorkspaceLocalFileView struct {
	Kind             string
	Content          string
	TotalLines       int64
	Language         string
	Truncated        bool
	SizeBytes        int64
	ResolvedPath     string
	RootRelativePath string
}

// ReadLocalFile serves the ReadLocalFile Host API RPC: the same app-only gate as
// ReadFile, the host decides which paths may be read, and the content is read
// per call with no host-side cache.
func (s *WorkspaceService) ReadLocalFile(ctx context.Context, principal, id, rootName, path string, startLine, endLine int64) (*WorkspaceLocalFileView, error) {
	if err := authorizeWorkspaceFileRead(principal); err != nil {
		return nil, err
	}
	if startLine < 0 || endLine < 0 {
		return nil, errcode.New(errcode.InvalidArgument, "line bounds must not be negative")
	}
	read, err := s.domain.ReadLocalFile(ctx, id, rootName, path, startLine, endLine)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	return &WorkspaceLocalFileView{
		Kind: read.Kind, Content: read.Content, TotalLines: read.TotalLines, Language: read.Language,
		Truncated: read.Truncated, SizeBytes: read.SizeBytes, ResolvedPath: read.ResolvedPath, RootRelativePath: read.RootRelativePath,
	}, nil
}

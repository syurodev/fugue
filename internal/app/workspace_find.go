package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workspace"
)

// WorkspaceFoundFile is one ranked Quick open result.
type WorkspaceFoundFile struct {
	RootName string
	Path     string
}

// WorkspaceFindView is the app boundary shape of one FindWorkspaceFiles answer.
// Paths in it never reach logs above DEBUG, errors or audit metadata.
type WorkspaceFindView struct {
	Files     []WorkspaceFoundFile
	Truncated bool
}

// FindFiles serves the FindWorkspaceFiles Host API RPC (file editor §5.1): the
// same app-only gate as ListDir, a bounded request, and an answer built from
// the host's in-memory file lists with no file content read.
func (s *WorkspaceService) FindFiles(ctx context.Context, principal, id, query string, limit int) (*WorkspaceFindView, error) {
	if err := authorizeWorkspaceFileRead(principal); err != nil {
		return nil, err
	}
	if limit < 0 || len(query) > workspace.FindQueryMaxBytes {
		return nil, errcode.New(errcode.InvalidArgument, "limit must not be negative and query is at most 256 bytes")
	}
	found, err := s.files.index.Find(ctx, id, query, limit)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	out := &WorkspaceFindView{Files: make([]WorkspaceFoundFile, 0, len(found.Matches)), Truncated: found.Truncated}
	for _, m := range found.Matches {
		out.Files = append(out.Files, WorkspaceFoundFile{RootName: m.RootName, Path: m.Path})
	}
	return out, nil
}

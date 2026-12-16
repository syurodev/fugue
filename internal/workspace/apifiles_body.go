package workspace

import (
	"context"
	"io"
)

// OpenWorkspaceFile opens a regular file inside a registered workspace root for
// streaming (for example HTTP file or multipart request bodies). It enforces
// the same root-confinement and symlink rules as ReadFile, refuses non-regular
// files (directories, FIFOs, devices), and rejects files larger than maxBytes.
// The caller closes the returned ReadCloser.
func (s *Service) OpenWorkspaceFile(ctx context.Context, workspaceID, rootName, relPath string, maxBytes int64) (io.ReadCloser, int64, error) {
	target, err := s.resolveFile(ctx, workspaceID, rootName, relPath)
	if err != nil {
		return nil, 0, err
	}
	if target.Protected {
		return nil, 0, NewError(ErrPathDenied, "protected paths cannot be read as request bodies")
	}
	f, info, err := openRegular(target.Path)
	if err != nil {
		return nil, 0, err
	}
	if maxBytes > 0 && info.Size() > maxBytes {
		closeReadOnly(f)
		return nil, 0, NewError(ErrFileTooLarge, "the file exceeds the maximum allowed size")
	}
	return f, info.Size(), nil
}

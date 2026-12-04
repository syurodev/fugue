package app

import (
	"context"

	"github.com/syurodev/fugue/internal/platform/errcode"
	"github.com/syurodev/fugue/internal/workspace"
)

// WorkspaceImageView is the app boundary shape of one confined image read
// (host-api v0.26 §5.4). Data never reaches logs, errors or audit metadata.
type WorkspaceImageView struct {
	Data      []byte
	MediaType string
	Width     int32
	Height    int32
}

// ReadLocalImage serves the ReadLocalImage Host API RPC (host-api v0.26
// §5.4): the same app-only gate as ReadFile, the host decides which paths may
// be read, and the bytes are returned per call with no host-side cache.
func (s *WorkspaceService) ReadLocalImage(ctx context.Context, principal, id, rootName, path string) (*WorkspaceImageView, error) {
	if err := authorizeWorkspaceFileRead(principal); err != nil {
		return nil, err
	}
	img, err := s.domain.ReadLocalImage(ctx, id, rootName, path)
	if err != nil {
		return nil, publicWorkspaceError(err)
	}
	// Both sides are capped far below int32 by workspace.ImageMaxSide.
	return &WorkspaceImageView{Data: img.Data, MediaType: img.MediaType, Width: int32(img.Width), Height: int32(img.Height)}, nil // #nosec G115 -- bounded by workspace.ImageMaxSide.
}

// imageErrorCode maps a ReadLocalImage refusal to its public code and message.
// workspaceErrorCode calls it for the four image codes only.
func imageErrorCode(code workspace.Code) (errcode.Code, string) {
	public := map[workspace.Code]struct {
		code    errcode.Code
		message string
	}{
		workspace.ErrImagePathNotAllowed: {errcode.ImagePathNotAllowed, "the image path is not allowed"},
		workspace.ErrImageNotFound:       {errcode.ImageNotFound, "the image was not found"},
		workspace.ErrImageTooLarge:       {errcode.ImageTooLarge, "the image exceeds the size limit"},
		workspace.ErrImageUnsupported:    {errcode.ImageUnsupportedType, "the file is not a supported image"},
	}[code]
	return public.code, public.message
}

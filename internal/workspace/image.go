package workspace

import (
	"context"
	"errors"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/syurodev/fugue/internal/imagehdr"
)

// The read-only local image read of host-api v0.26 §5.4 (FUG-156). The path
// comes from transcript markdown, so it is untrusted data: it is accepted only
// inside a workspace root or the OS temp directory (files owned by the host's
// uid), and the content must be a raster image of bounded size.

const (
	// ImageMaxBytes is the largest image file ReadLocalImage returns (10 MiB).
	ImageMaxBytes = 10 << 20
	// ImageMaxSide is the largest accepted width or height, in pixels.
	ImageMaxSide = imagehdr.MaxSide
	// ImageMaxPixels is the largest accepted width times height (50 megapixels).
	ImageMaxPixels = imagehdr.MaxPixels

	mediaPNG  = imagehdr.MediaPNG
	mediaJPEG = imagehdr.MediaJPEG
	mediaGIF  = imagehdr.MediaGIF
	mediaWebP = imagehdr.MediaWebP
)

// Image is one confined ReadLocalImage result. Data is the file's bytes; the
// caller must keep it and the path out of logs, errors and audit metadata.
type Image struct {
	Data      []byte
	MediaType string
	Width     int
	Height    int
}

// imageZone is the directory an image path resolved into and its path relative
// to it. temp is true for the shared OS temp directory, which adds the owner
// and runtime-directory conditions.
type imageZone struct {
	root string
	rel  string
	temp bool
}

// ReadLocalImage reads a local raster image for the transcript. A relative
// path is relative to the named root; an absolute path must resolve (after
// symlinks) into a registered root of the workspace or into the OS temp
// directory. Everything else is refused with an image.* code.
func (s *Service) ReadLocalImage(ctx context.Context, workspaceID, rootName, path string) (*Image, error) {
	if path == "" || strings.ContainsRune(path, 0) {
		return nil, NewError(ErrImagePathNotAllowed, "the path is empty or invalid")
	}
	zone, err := s.imageZoneOf(ctx, workspaceID, rootName, path)
	if err != nil {
		return nil, err
	}
	raw, err := s.openImage(zone)
	if err != nil {
		return nil, err
	}
	return inspectImage(raw)
}

func (s *Service) imageZoneOf(ctx context.Context, workspaceID, rootName, path string) (imageZone, error) {
	if !filepath.IsAbs(path) {
		root, err := s.confinedRoot(ctx, workspaceID, rootName)
		if err != nil {
			return imageZone{}, err
		}
		resolved, err := resolveInsideRoot(root, path)
		if err != nil {
			return imageZone{}, imageRefusal(err)
		}
		return relativeZone(root, resolved, false)
	}
	return s.absoluteZone(ctx, workspaceID, path)
}

// absoluteZone resolves an absolute path (symlinks first) and accepts it only
// inside a registered root of the workspace or, with the extra conditions, the
// OS temp directory. A ".." element is refused outright rather than cleaned.
func (s *Service) absoluteZone(ctx context.Context, workspaceID, path string) (imageZone, error) {
	if slices.Contains(strings.Split(filepath.ToSlash(path), "/"), "..") {
		return imageZone{}, NewError(ErrImagePathNotAllowed, "the path contains a parent reference")
	}
	resolved, err := filepath.EvalSymlinks(filepath.Clean(path))
	if err != nil {
		return imageZone{}, NewError(ErrImageNotFound, "the image does not exist")
	}
	ws, err := s.GetWorkspace(ctx, workspaceID)
	if err != nil {
		return imageZone{}, err
	}
	for _, r := range ws.Roots {
		if IsRootMissing(r) {
			continue
		}
		if root, evalErr := filepath.EvalSymlinks(r.Path); evalErr == nil && withinDir(root, resolved) {
			return relativeZone(root, resolved, false)
		}
	}
	return s.tempZone(resolved)
}

// tempZone accepts resolved only inside the OS temp directory and outside
// Fugue's own runtime, data and home directories.
func (s *Service) tempZone(resolved string) (imageZone, error) {
	temp := s.tempDir
	if temp == "" {
		temp = os.TempDir()
	}
	root, err := filepath.EvalSymlinks(temp)
	if err != nil || !withinDir(root, resolved) {
		return imageZone{}, NewError(ErrImagePathNotAllowed, "the path is outside the workspace roots and the temp directory")
	}
	own := []string{s.paths.RuntimeDir, s.paths.DataDir, s.paths.FugueHome}
	for _, dir := range own {
		if dir == "" {
			continue
		}
		if real, evalErr := filepath.EvalSymlinks(dir); evalErr == nil {
			dir = real
		}
		if withinDir(dir, resolved) {
			return imageZone{}, NewError(ErrImagePathNotAllowed, "the path is inside a Fugue directory")
		}
	}
	return relativeZone(root, resolved, true)
}

func relativeZone(root, resolved string, temp bool) (imageZone, error) {
	rel, err := filepath.Rel(root, resolved)
	if err != nil {
		return imageZone{}, NewError(ErrImagePathNotAllowed, "the path is outside the allowed directories")
	}
	return imageZone{root: root, rel: rel, temp: temp}, nil
}

// withinDir reports whether p is strictly inside dir (both already resolved).
func withinDir(dir, p string) bool {
	rel, err := filepath.Rel(dir, p)
	return err == nil && rel != "." && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator))
}

// imageRefusal maps the file-read path errors onto the image codes.
func imageRefusal(err error) error {
	if code := CodeOf(err); code == ErrPathOutsideRoot {
		return NewError(ErrImagePathNotAllowed, "the path is outside the workspace root")
	} else if code == ErrFileNotFound {
		return NewError(ErrImageNotFound, "the image does not exist")
	}
	return err
}

// openImage opens the file once, inside the zone root, without following a
// final symlink and without blocking on a FIFO, and decides on the opened
// descriptor alone: there is no check before the open to race with.
func (s *Service) openImage(zone imageZone) (raw []byte, retErr error) {
	root, err := os.OpenRoot(zone.root)
	if err != nil {
		return nil, NewError(ErrImageNotFound, "the zone could not be opened")
	}
	defer func() {
		if cerr := root.Close(); cerr != nil && retErr == nil {
			retErr = WrapError(ErrImageNotFound, "close the zone", cerr)
		}
	}()
	f, err := root.OpenFile(zone.rel, imageOpenFlags, 0)
	if err != nil {
		return nil, NewError(ErrImageNotFound, "the image could not be opened")
	}
	defer func() {
		if cerr := f.Close(); cerr != nil && retErr == nil {
			retErr = WrapError(ErrImageNotFound, "close the image", cerr)
		}
	}()
	info, err := f.Stat()
	if err != nil {
		return nil, NewError(ErrImageNotFound, "the image could not be inspected")
	}
	if checkErr := s.checkOpenedImage(info, zone.temp); checkErr != nil {
		return nil, checkErr
	}
	data, err := io.ReadAll(io.LimitReader(f, ImageMaxBytes+1))
	if err != nil {
		return nil, WrapError(ErrImageNotFound, "read the image", err)
	}
	if len(data) > ImageMaxBytes {
		return nil, NewError(ErrImageTooLarge, "the image exceeds the 10 MiB limit")
	}
	return data, nil
}

// checkOpenedImage applies the rules that need the opened file's own stat:
// a regular file, owned by the host's uid in the temp zone, within the size limit.
func (s *Service) checkOpenedImage(info os.FileInfo, temp bool) error {
	if !info.Mode().IsRegular() {
		return NewError(ErrImageNotFound, "the path is not a regular file")
	}
	if temp {
		if uid, err := s.statUID(info); err != nil || uid != s.hostUID() {
			return NewError(ErrImagePathNotAllowed, "the temp file is not owned by the host user")
		}
	}
	if info.Size() > ImageMaxBytes {
		return NewError(ErrImageTooLarge, "the image exceeds the 10 MiB limit")
	}
	return nil
}

// inspectImage judges the bytes of an opened image with the shared header rules.
func inspectImage(raw []byte) (*Image, error) {
	info, err := imagehdr.Inspect(raw)
	switch {
	case errors.Is(err, imagehdr.ErrTooLarge):
		return nil, NewError(ErrImageTooLarge, "the image dimensions exceed the limit")
	case err != nil:
		return nil, NewError(ErrImageUnsupported, "only PNG, JPEG, GIF and WebP images are supported")
	}
	return &Image{Data: raw, MediaType: info.MediaType, Width: info.Width, Height: info.Height}, nil
}

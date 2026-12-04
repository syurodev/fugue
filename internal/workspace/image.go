package workspace

import (
	"bytes"
	"context"
	"image"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strings"

	// The decoders register their formats for image.DecodeConfig, which reads
	// only the header, so a small file that expands huge is never decoded.
	_ "image/gif"
	_ "image/jpeg"
	_ "image/png"
)

// The read-only local image read of host-api v0.26 §5.4 (FUG-156). The path
// comes from transcript markdown, so it is untrusted data: it is accepted only
// inside a workspace root or the OS temp directory (files owned by the host's
// uid), and the content must be a raster image of bounded size.

const (
	// ImageMaxBytes is the largest image file ReadLocalImage returns (10 MiB).
	ImageMaxBytes = 10 << 20
	// ImageMaxSide is the largest accepted width or height, in pixels.
	ImageMaxSide = 16384
	// ImageMaxPixels is the largest accepted width times height (50 megapixels).
	ImageMaxPixels = 50_000_000

	mediaPNG  = "image/png"
	mediaJPEG = "image/jpeg"
	mediaGIF  = "image/gif"
	mediaWebP = "image/webp"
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
	return decodeImageHeader(raw)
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

// decodeImageHeader sniffs the type from magic bytes (never the extension),
// reads the dimensions from the header and enforces the dimension caps.
func decodeImageHeader(raw []byte) (*Image, error) {
	media := sniffImageType(raw)
	if media == "" {
		return nil, NewError(ErrImageUnsupported, "only PNG, JPEG, GIF and WebP images are supported")
	}
	var w, h int
	if media == mediaWebP {
		var ok bool
		if w, h, ok = webpSize(raw); !ok {
			return nil, NewError(ErrImageUnsupported, "the WebP header is not readable")
		}
	} else {
		cfg, _, err := image.DecodeConfig(bytes.NewReader(raw))
		if err != nil {
			return nil, NewError(ErrImageUnsupported, "the image header is not readable")
		}
		w, h = cfg.Width, cfg.Height
	}
	if w <= 0 || h <= 0 {
		return nil, NewError(ErrImageUnsupported, "the image has no dimensions")
	}
	if w > ImageMaxSide || h > ImageMaxSide || int64(w)*int64(h) > ImageMaxPixels {
		return nil, NewError(ErrImageTooLarge, "the image dimensions exceed the limit")
	}
	return &Image{Data: raw, MediaType: media, Width: w, Height: h}, nil
}

func sniffImageType(b []byte) string {
	switch {
	case bytes.HasPrefix(b, []byte("\x89PNG\r\n\x1a\n")):
		return mediaPNG
	case bytes.HasPrefix(b, []byte{0xFF, 0xD8, 0xFF}):
		return mediaJPEG
	case bytes.HasPrefix(b, []byte("GIF87a")), bytes.HasPrefix(b, []byte("GIF89a")):
		return mediaGIF
	case len(b) >= 12 && bytes.Equal(b[0:4], []byte("RIFF")) && bytes.Equal(b[8:12], []byte("WEBP")):
		return mediaWebP
	default:
		return ""
	}
}

// webpSize reads the canvas size from the first chunk: VP8 (lossy), VP8L
// (lossless) or VP8X (extended). It needs only the header bytes.
func webpSize(b []byte) (width, height int, ok bool) {
	if len(b) < 20 {
		return 0, 0, false
	}
	data := b[20:]
	switch string(b[12:16]) {
	case "VP8 ":
		return webpLossySize(data)
	case "VP8L":
		return webpLosslessSize(data)
	case "VP8X":
		return webpExtendedSize(data)
	default:
		return 0, 0, false
	}
}

// webpLossySize reads the 14-bit sizes after the frame tag and start code.
func webpLossySize(d []byte) (width, height int, ok bool) {
	if len(d) < 10 || d[3] != 0x9d || d[4] != 0x01 || d[5] != 0x2a {
		return 0, 0, false
	}
	return int(d[6]) | int(d[7]&0x3f)<<8, int(d[8]) | int(d[9]&0x3f)<<8, true
}

// webpLosslessSize reads the two 14-bit "size minus one" fields after the signature byte.
func webpLosslessSize(d []byte) (width, height int, ok bool) {
	if len(d) < 5 || d[0] != 0x2f {
		return 0, 0, false
	}
	bits := uint32(d[1]) | uint32(d[2])<<8 | uint32(d[3])<<16 | uint32(d[4])<<24
	return int(bits&0x3fff) + 1, int(bits>>14&0x3fff) + 1, true
}

// webpExtendedSize reads the two 24-bit "canvas size minus one" fields after the flags.
func webpExtendedSize(d []byte) (width, height int, ok bool) {
	if len(d) < 10 {
		return 0, 0, false
	}
	return (int(d[4]) | int(d[5])<<8 | int(d[6])<<16) + 1, (int(d[7]) | int(d[8])<<8 | int(d[9])<<16) + 1, true
}

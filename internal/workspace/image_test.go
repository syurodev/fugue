package workspace

import (
	"bytes"
	"encoding/binary"
	"hash/crc32"
	"image"
	"image/color"
	"image/gif"
	"image/jpeg"
	"image/png"
	"os"
	"path/filepath"
	"testing"
)

const imageTestPNGName = "shot.png"

// imageFixture is one workspace with a root repo, an OS temp stand-in ostmp
// (the service's second zone) and an outside directory in neither zone.
type imageFixture struct {
	svc     *Service
	wsID    string
	root    string
	ostmp   string
	outside string
	base    string
}

func newImageFixture(t *testing.T) *imageFixture {
	t.Helper()
	f := newTestFixture(t)
	root := filepath.Join(f.tempDir, "repo")
	ostmp := filepath.Join(f.tempDir, "ostmp")
	for _, dir := range []string{root, ostmp} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	f.svc.tempDir = ostmp
	// A runtime dir that is not named fugue-<uid>, as XDG_RUNTIME_DIR may be.
	f.svc.paths.RuntimeDir = filepath.Join(ostmp, "xdg-run")
	ws, err := f.svc.CreateWorkspace(t.Context(), CreateWorkspaceRequest{
		Name:    "images",
		Roots:   []RootSpec{{Name: testMainRoot, Path: root, Access: AccessReadWrite}},
		HomeDir: filepath.Join(f.tempDir, "userhome"),
	})
	if err != nil {
		t.Fatalf("create workspace: %v", err)
	}
	return &imageFixture{svc: f.svc, wsID: ws.ID, root: root, ostmp: ostmp, outside: t.TempDir(), base: f.tempDir}
}

func (f *imageFixture) put(t *testing.T, dir, name string, data []byte) string {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
	return path
}

func (f *imageFixture) read(t *testing.T, path string) (*Image, Code) {
	t.Helper()
	img, err := f.svc.ReadLocalImage(t.Context(), f.wsID, testMainRoot, path)
	return img, CodeOf(err)
}

func encodePNG(t *testing.T) []byte {
	t.Helper()
	im := image.NewRGBA(image.Rect(0, 0, 3, 2))
	im.Set(0, 0, color.RGBA{R: 255, A: 255})
	var buf bytes.Buffer
	if err := png.Encode(&buf, im); err != nil {
		t.Fatal(err)
	}
	return buf.Bytes()
}

// pngHeader is a signature plus a valid IHDR for a w x h grayscale image and
// nothing else: enough for DecodeConfig, never decodable, like a tiny file
// that claims a huge canvas.
func pngHeader(w, h uint32) []byte {
	ihdr := binary.BigEndian.AppendUint32(nil, w)
	ihdr = binary.BigEndian.AppendUint32(ihdr, h)
	ihdr = append(ihdr, 8, 0, 0, 0, 0) // 8-bit grayscale, deflate, no filter, no interlace
	body := append([]byte("IHDR"), ihdr...)
	out := append([]byte("\x89PNG\r\n\x1a\n"), binary.BigEndian.AppendUint32(nil, 13)...)
	out = append(out, body...)
	return binary.BigEndian.AppendUint32(out, crc32.ChecksumIEEE(body))
}

// webpHeader is a RIFF/WebP container with one chunk. The host reads only the
// canvas size from the chunk payload, so both length fields stay zero.
func webpHeader(chunk string, payload []byte) []byte {
	out := []byte("RIFF\x00\x00\x00\x00WEBP" + chunk + "\x00\x00\x00\x00")
	return append(out, payload...)
}

// TestHAE16ReadLocalImageAllowsBothZones proves the allowed half of HA-E16
// (host-api v0.26 §5.4): a relative path and an absolute path inside the
// workspace root, and a host-owned file in the OS temp directory, each return
// the bytes, the sniffed media type and the header dimensions.
func TestHAE16ReadLocalImageAllowsBothZones(t *testing.T) {
	t.Parallel()
	f := newImageFixture(t)
	pngData := encodePNG(t)
	f.put(t, f.root, filepath.Join("out", imageTestPNGName), pngData)
	abs := f.put(t, f.ostmp, "agent-shot", pngData) // no extension: the type comes from the bytes
	for name, path := range map[string]string{
		"relative in root": filepath.Join("out", imageTestPNGName),
		"absolute in root": filepath.Join(f.root, "out", imageTestPNGName),
		"os temp":          abs,
	} {
		img, code := f.read(t, path)
		if code != "" || img == nil {
			t.Fatalf("%s: code %q", name, code)
		}
		if img.MediaType != mediaPNG || img.Width != 3 || img.Height != 2 || !bytes.Equal(img.Data, pngData) {
			t.Fatalf("%s: got %s %dx%d", name, img.MediaType, img.Width, img.Height)
		}
	}
}

// TestHAE16ReadLocalImageSniffsEveryFormat covers the four accepted types,
// including WebP's three header forms, read from the header only.
func TestHAE16ReadLocalImageSniffsEveryFormat(t *testing.T) {
	t.Parallel()
	f := newImageFixture(t)
	var jpg, gifData bytes.Buffer
	if err := jpeg.Encode(&jpg, image.NewGray(image.Rect(0, 0, 4, 5)), nil); err != nil {
		t.Fatal(err)
	}
	if err := gif.Encode(&gifData, image.NewPaletted(image.Rect(0, 0, 6, 7), color.Palette{color.Black, color.White}), nil); err != nil {
		t.Fatal(err)
	}
	vp8 := []byte{0, 0, 0, 0x9d, 0x01, 0x2a, 8, 0, 9, 0}
	vp8l := []byte{0x2f, 9, 0, 0, 0} // width-1 = 9, height-1 = 0
	vp8x := []byte{0, 0, 0, 0, 10, 0, 0, 11, 0, 0}
	for name, tc := range map[string]struct {
		data []byte
		want string
		w, h int
	}{
		"jpeg":          {jpg.Bytes(), mediaJPEG, 4, 5},
		"gif":           {gifData.Bytes(), mediaGIF, 6, 7},
		"webp lossy":    {webpHeader("VP8 ", vp8), mediaWebP, 8, 9},
		"webp lossless": {webpHeader("VP8L", vp8l), mediaWebP, 10, 1},
		"webp extended": {webpHeader("VP8X", vp8x), mediaWebP, 11, 12},
	} {
		// The extension lies on purpose: only the bytes decide.
		f.put(t, f.root, name+".txt", tc.data)
		img, code := f.read(t, name+".txt")
		if code != "" || img.MediaType != tc.want || img.Width != tc.w || img.Height != tc.h {
			t.Fatalf("%s: code %q got %+v", name, code, img)
		}
	}
}

// TestHAE16ReadLocalImageRefusesWithTypedCodes proves the refusal half of
// HA-E16: each reason maps to its own code and returns no bytes.
func TestHAE16ReadLocalImageRefusesWithTypedCodes(t *testing.T) {
	t.Parallel()
	f := newImageFixture(t)
	pngData := encodePNG(t)
	secret := f.put(t, f.outside, "secret.png", pngData)
	if err := os.Symlink(secret, filepath.Join(f.root, "link-out.png")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(secret, filepath.Join(f.ostmp, "link-out.png")); err != nil {
		t.Fatal(err)
	}
	f.put(t, f.ostmp, filepath.Join("xdg-run", "fugue", "host.png"), pngData)
	f.put(t, f.base, filepath.Join("datadir", "data.png"), pngData)
	f.put(t, f.root, "vector.png", []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="1" height="1"/>`))
	f.put(t, f.root, "notes.png", []byte("plain text, not an image"))
	f.put(t, f.root, "huge-file.png", append(pngData[:len(pngData):len(pngData)], make([]byte, ImageMaxBytes)...))
	f.put(t, f.root, "wide.png", pngHeader(ImageMaxSide+1, 10))
	f.put(t, f.root, "megapixels.png", pngHeader(10000, 6000))
	if err := os.MkdirAll(filepath.Join(f.root, "dir.png"), 0o700); err != nil {
		t.Fatal(err)
	}

	for name, tc := range map[string]struct {
		path string
		want Code
	}{
		"absolute outside both zones": {secret, ErrImagePathNotAllowed},
		"dotdot relative":             {filepath.Join("..", "..", "outside", "secret.png"), ErrImagePathNotAllowed},
		"dotdot absolute":             {f.root + "/../ostmp/x.png", ErrImagePathNotAllowed},
		"symlink out of root":         {"link-out.png", ErrImagePathNotAllowed},
		"symlink out of temp":         {filepath.Join(f.ostmp, "link-out.png"), ErrImagePathNotAllowed},
		"fugue runtime directory":     {filepath.Join(f.ostmp, "xdg-run", "fugue", "host.png"), ErrImagePathNotAllowed},
		"fugue data directory":        {filepath.Join(f.base, "datadir", "data.png"), ErrImagePathNotAllowed},
		"svg with a png name":         {"vector.png", ErrImageUnsupported},
		"text with a png name":        {"notes.png", ErrImageUnsupported},
		"file over 10 MiB":            {"huge-file.png", ErrImageTooLarge},
		"side over the cap":           {"wide.png", ErrImageTooLarge},
		"pixels over the cap":         {"megapixels.png", ErrImageTooLarge},
		"directory":                   {"dir.png", ErrImageNotFound},
		"missing relative":            {"nope.png", ErrImageNotFound},
		"missing absolute":            {filepath.Join(f.ostmp, "nope.png"), ErrImageNotFound},
		"empty path":                  {"", ErrImagePathNotAllowed},
	} {
		switch name {
		case "fugue data directory":
			f.svc.tempDir = f.base // the data directory lives inside this stand-in temp dir
		default:
			f.svc.tempDir = f.ostmp
		}
		img, code := f.read(t, tc.path)
		if code != tc.want || img != nil {
			t.Errorf("%s: code %q (image %v), want %q", name, code, img != nil, tc.want)
		}
	}
}

// TestHAE16ReadLocalImageRefusesTempFilesOfAnotherUID proves the owner check
// of the temp zone: a file owned by a different uid than the host's is
// refused, while the same file inside a workspace root is not subject to it.
func TestHAE16ReadLocalImageRefusesTempFilesOfAnotherUID(t *testing.T) {
	t.Parallel()
	f := newImageFixture(t)
	f.svc.hostUID = func() int { return os.Getuid() + 1 }
	pngData := encodePNG(t)
	other := f.put(t, f.ostmp, "other-user.png", pngData)
	if _, code := f.read(t, other); code != ErrImagePathNotAllowed {
		t.Fatalf("temp file of another uid: code %q", code)
	}
	f.put(t, f.root, "mine.png", pngData)
	if _, code := f.read(t, "mine.png"); code != "" {
		t.Fatalf("root file: code %q", code)
	}
}

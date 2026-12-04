package app

import (
	"bytes"
	"image"
	"image/png"
	"testing"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// TestHAE16ReadLocalImageIsAppOnlyAndTyped proves the host-level half of
// HA-E16 (host-api v0.26 §5.4): only the app client kind reads an image, the
// image comes back with its media type and dimensions, and a refusal carries
// the public image.* code.
func TestHAE16ReadLocalImageIsAppOnlyAndTyped(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	var buf bytes.Buffer
	if err := png.Encode(&buf, image.NewRGBA(image.Rect(0, 0, 5, 4))); err != nil {
		t.Fatal(err)
	}
	f.write(t, "shot.png", buf.String())
	f.write(t, "notes.md", "# not an image\n")
	ctx := t.Context()

	img, err := f.rt.ReadLocalImage(ctx, string(KindApp), f.ws.ID, "main", "shot.png")
	if err != nil {
		t.Fatalf("app read: %v", err)
	}
	if img.MediaType != "image/png" || img.Width != 5 || img.Height != 4 || !bytes.Equal(img.Data, buf.Bytes()) {
		t.Fatalf("app read = %s %dx%d", img.MediaType, img.Width, img.Height)
	}
	for _, principal := range []string{PrincipalSession, string(KindTUI), string(KindCLI), string(KindAppBackground)} {
		if _, deniedErr := f.rt.ReadLocalImage(ctx, principal, f.ws.ID, "main", "shot.png"); errcode.CodeOf(deniedErr) != errcode.PermissionDenied {
			t.Fatalf("%s image read error = %v, want permission_denied", principal, deniedErr)
		}
	}
	for name, tc := range map[string]struct {
		path string
		code errcode.Code
	}{
		"outside": {"/etc/hosts", errcode.ImagePathNotAllowed},
		"symlink": {"link-out.txt", errcode.ImagePathNotAllowed},
		"not-img": {"notes.md", errcode.ImageUnsupportedType},
		"gone":    {"nope.png", errcode.ImageNotFound},
	} {
		if _, readErr := f.rt.ReadLocalImage(ctx, string(KindApp), f.ws.ID, "main", tc.path); errcode.CodeOf(readErr) != tc.code {
			t.Fatalf("%s image read error = %v, want %v", name, readErr, tc.code)
		}
	}
}

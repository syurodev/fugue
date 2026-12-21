package imagehdr

import (
	"bytes"
	"errors"
	"image"

	// The decoders register their formats for image.DecodeConfig, which reads only the header.
	_ "image/gif"
	_ "image/jpeg"
	_ "image/png"
)

const (
	// MaxSide is the largest accepted width or height, in pixels.
	MaxSide = 16384
	// MaxPixels is the largest accepted width times height (50 megapixels).
	MaxPixels = 50_000_000

	// MediaPNG is the media type Inspect reports for a PNG.
	MediaPNG = "image/png"
	// MediaJPEG is the media type Inspect reports for a JPEG.
	MediaJPEG = "image/jpeg"
	// MediaGIF is the media type Inspect reports for a GIF.
	MediaGIF = "image/gif"
	// MediaWebP is the media type Inspect reports for a WebP.
	MediaWebP = "image/webp"
)

// The refusals of Inspect.
var (
	ErrUnsupported = errors.New("imagehdr: only PNG, JPEG, GIF and WebP images are supported")
	ErrTooLarge    = errors.New("imagehdr: the image dimensions exceed the limit")
)

// Info is what the header of an image says.
type Info struct {
	MediaType string
	Width     int
	Height    int
}

// Inspect sniffs the type from magic bytes (never the extension or a Content-Type), reads the dimensions
// from the header and enforces the dimension caps. It never decodes the pixels. The result is ErrUnsupported
// (not a PNG, JPEG, GIF or WebP, or no readable header) or ErrTooLarge (a side or the area over the cap).
func Inspect(raw []byte) (Info, error) {
	media := sniff(raw)
	if media == "" {
		return Info{}, ErrUnsupported
	}
	var w, h int
	if media == MediaWebP {
		var ok bool
		if w, h, ok = webpSize(raw); !ok {
			return Info{}, ErrUnsupported
		}
	} else {
		cfg, _, err := image.DecodeConfig(bytes.NewReader(raw))
		if err != nil {
			return Info{}, ErrUnsupported
		}
		w, h = cfg.Width, cfg.Height
	}
	if w <= 0 || h <= 0 {
		return Info{}, ErrUnsupported
	}
	if w > MaxSide || h > MaxSide || int64(w)*int64(h) > MaxPixels {
		return Info{}, ErrTooLarge
	}
	return Info{MediaType: media, Width: w, Height: h}, nil
}

func sniff(b []byte) string {
	switch {
	case bytes.HasPrefix(b, []byte("\x89PNG\r\n\x1a\n")):
		return MediaPNG
	case bytes.HasPrefix(b, []byte{0xFF, 0xD8, 0xFF}):
		return MediaJPEG
	case bytes.HasPrefix(b, []byte("GIF87a")), bytes.HasPrefix(b, []byte("GIF89a")):
		return MediaGIF
	case len(b) >= 12 && bytes.Equal(b[0:4], []byte("RIFF")) && bytes.Equal(b[8:12], []byte("WEBP")):
		return MediaWebP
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

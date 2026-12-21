package imagehdr

import (
	"bytes"
	"encoding/binary"
	"errors"
	"hash/crc32"
	"image"
	"image/gif"
	"image/jpeg"
	"image/png"
	"testing"
)

func pngHeader(w, h uint32) []byte {
	ihdr := binary.BigEndian.AppendUint32(nil, w)
	ihdr = binary.BigEndian.AppendUint32(ihdr, h)
	ihdr = append(ihdr, 8, 0, 0, 0, 0)
	body := append([]byte("IHDR"), ihdr...)
	out := append([]byte("\x89PNG\r\n\x1a\n"), binary.BigEndian.AppendUint32(nil, 13)...)
	out = append(out, body...)
	return binary.BigEndian.AppendUint32(out, crc32.ChecksumIEEE(body))
}

func webp(chunk string, payload []byte) []byte {
	return append([]byte("RIFF\x00\x00\x00\x00WEBP"+chunk+"\x00\x00\x00\x00"), payload...)
}

func encoded(t *testing.T, w, h int) (pngData, jpegData, gifData []byte) {
	t.Helper()
	img := image.NewGray(image.Rect(0, 0, w, h))
	var p, j, g bytes.Buffer
	if err := png.Encode(&p, img); err != nil {
		t.Fatal(err)
	}
	if err := jpeg.Encode(&j, img, nil); err != nil {
		t.Fatal(err)
	}
	if err := gif.Encode(&g, img, nil); err != nil {
		t.Fatal(err)
	}
	return p.Bytes(), j.Bytes(), g.Bytes()
}

// vp8 is the payload of a lossy chunk: a frame tag, the start code and two 14-bit sizes.
func vp8(w, h uint16) []byte {
	out := []byte{0, 0, 0, 0x9d, 0x01, 0x2a}
	out = binary.LittleEndian.AppendUint16(out, w)
	return binary.LittleEndian.AppendUint16(out, h)
}

// vp8l is the payload of a lossless chunk: the signature and two 14-bit "size minus one" fields.
func vp8l(w, h uint32) []byte {
	return binary.LittleEndian.AppendUint32([]byte{0x2f}, (w-1)|(h-1)<<14)
}

// vp8x is the payload of an extended chunk: flags, then two 24-bit "canvas size minus one" fields.
func vp8x(w, h uint32) []byte {
	out := []byte{0, 0, 0, 0}
	out = binary.LittleEndian.AppendUint32(out, w-1)[:7]
	return binary.LittleEndian.AppendUint32(out, h-1)[:10]
}

func TestInspectReadsTypeAndSizeFromTheBytes(t *testing.T) {
	t.Parallel()
	pngData, jpegData, gifData := encoded(t, 3, 2)
	cases := map[string]struct {
		raw   []byte
		media string
		w, h  int
	}{
		"png":           {pngData, MediaPNG, 3, 2},
		"jpeg":          {jpegData, MediaJPEG, 3, 2},
		"gif":           {gifData, MediaGIF, 3, 2},
		"gif87a":        {append([]byte("GIF87a"), gifData[6:]...), MediaGIF, 3, 2},
		"webp lossy":    {webp("VP8 ", vp8(8, 9)), MediaWebP, 8, 9},
		"webp lossless": {webp("VP8L", vp8l(10, 1)), MediaWebP, 10, 1},
		"webp extended": {webp("VP8X", vp8x(11, 12)), MediaWebP, 11, 12},
		"webp at cap":   {webp("VP8X", vp8x(MaxSide, 3000)), MediaWebP, MaxSide, 3000},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			info, err := Inspect(c.raw)
			if err != nil || info.MediaType != c.media || info.Width != c.w || info.Height != c.h {
				t.Fatalf("%+v, %v; want %s %dx%d", info, err, c.media, c.w, c.h)
			}
		})
	}
}

func TestInspectRefuses(t *testing.T) {
	t.Parallel()
	pngData, _, _ := encoded(t, 3, 2)
	cases := map[string]struct {
		raw  []byte
		want error
	}{
		"svg":                   {[]byte(`<svg xmlns="http://www.w3.org/2000/svg"/>`), ErrUnsupported},
		"empty":                 {nil, ErrUnsupported},
		"one byte":              {[]byte{0xff}, ErrUnsupported},
		"html":                  {[]byte("<html>"), ErrUnsupported},
		"png signature only":    {pngData[:8], ErrUnsupported},
		"png cut in the header": {pngData[:20], ErrUnsupported},
		"jpeg magic only":       {[]byte{0xff, 0xd8, 0xff}, ErrUnsupported},
		"gif magic only":        {[]byte("GIF89a"), ErrUnsupported},
		"riff but not webp":     {[]byte("RIFF\x00\x00\x00\x00WAVEfmt \x00\x00\x00\x00"), ErrUnsupported},
		"webp too short":        {[]byte("RIFF\x00\x00\x00\x00WEBPVP8 "), ErrUnsupported},
		"webp unknown chunk":    {webp("ABCD", vp8(1, 1)), ErrUnsupported},
		"webp lossy short":      {webp("VP8 ", vp8(1, 1)[:6]), ErrUnsupported},
		"webp lossy no code":    {webp("VP8 ", make([]byte, 10)), ErrUnsupported},
		"webp lossless empty":   {webp("VP8L", nil), ErrUnsupported},
		"webp lossless no sig":  {webp("VP8L", make([]byte, 5)), ErrUnsupported},
		"webp extended short":   {webp("VP8X", make([]byte, 9)), ErrUnsupported},
		"png zero width":        {pngHeader(0, 10), ErrUnsupported},
		"png zero height":       {pngHeader(10, 0), ErrUnsupported},
		"png wide":              {pngHeader(MaxSide+1, 10), ErrTooLarge},
		"png tall":              {pngHeader(10, MaxSide+1), ErrTooLarge},
		"png many pixels":       {pngHeader(10000, 10000), ErrTooLarge},
		"webp wide":             {webp("VP8X", vp8x(MaxSide+1, 1)), ErrTooLarge},
		"webp many pixels":      {webp("VP8X", vp8x(MaxSide, MaxSide)), ErrTooLarge},
	}
	for name, c := range cases {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			if _, err := Inspect(c.raw); !errors.Is(err, c.want) {
				t.Fatalf("error = %v, want %v", err, c.want)
			}
		})
	}
}

package imagehdr

import (
	"bytes"
	"encoding/binary"
	"errors"
	"hash/crc32"
	"image"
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

func TestInspectReadsTypeAndSizeFromTheBytes(t *testing.T) {
	t.Parallel()
	var buf bytes.Buffer
	if err := png.Encode(&buf, image.NewGray(image.Rect(0, 0, 3, 2))); err != nil {
		t.Fatal(err)
	}
	vp8l := []byte{0x2f, 9, 0, 0, 0} // (9&0x3fff)+1 = 10 wide, 1 high
	cases := map[string]struct {
		raw   []byte
		media string
		w, h  int
	}{
		"png":           {buf.Bytes(), MediaPNG, 3, 2},
		"webp lossless": {webp("VP8L", vp8l), MediaWebP, 10, 1},
	}
	for name, c := range cases {
		info, err := Inspect(c.raw)
		if err != nil || info.MediaType != c.media || info.Width != c.w || info.Height != c.h {
			t.Errorf("%s: %+v, %v; want %s %dx%d", name, info, err, c.media, c.w, c.h)
		}
	}
}

func TestInspectRefuses(t *testing.T) {
	t.Parallel()
	cases := map[string]struct {
		raw  []byte
		want error
	}{
		"svg":         {[]byte(`<svg xmlns="http://www.w3.org/2000/svg"/>`), ErrUnsupported},
		"empty":       {nil, ErrUnsupported},
		"html":        {[]byte("<html>"), ErrUnsupported},
		"bad webp":    {webp("VP8L", nil), ErrUnsupported},
		"wide":        {pngHeader(MaxSide+1, 10), ErrTooLarge},
		"many pixels": {pngHeader(10000, 10000), ErrTooLarge},
	}
	for name, c := range cases {
		if _, err := Inspect(c.raw); !errors.Is(err, c.want) {
			t.Errorf("%s: error = %v, want %v", name, err, c.want)
		}
	}
}

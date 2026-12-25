package imagehdr

import (
	"bytes"
	"encoding/base64"
	"encoding/binary"
	"encoding/json"
	"errors"
	"flag"
	"hash/crc32"
	"image"
	"image/color"
	"image/gif"
	"image/jpeg"
	"image/png"
	"maps"
	"os"
	"slices"
	"testing"

	"github.com/google/go-cmp/cmp"
)

// rustVectorFile is read by the Rust port of Inspect (core/crates/imagehdr).
const rustVectorFile = "../../core/crates/imagehdr/testdata/vectors.json"

type headerVector struct {
	Name    string `json:"name"`
	Raw     string `json:"raw"`
	Media   string `json:"media"`
	Width   int    `json:"width"`
	Height  int    `json:"height"`
	Refusal string `json:"refusal"`
}

func pngChunk(out []byte, kind string, data []byte) []byte {
	body := append([]byte(kind), data...)
	out = binary.BigEndian.AppendUint32(out, uint32(len(data)&0x7fffffff))
	out = append(out, body...)
	return binary.BigEndian.AppendUint32(out, crc32.ChecksumIEEE(body))
}

// pngOf is a PNG signature, an IHDR of the given fields and more chunks.
func pngOf(width, height uint32, depth, colour, compression, filter, interlace byte, chunks ...[]byte) []byte {
	ihdr := binary.BigEndian.AppendUint32(nil, width)
	ihdr = binary.BigEndian.AppendUint32(ihdr, height)
	out := pngChunk([]byte("\x89PNG\r\n\x1a\n"), "IHDR", append(ihdr, depth, colour, compression, filter, interlace))
	for _, c := range chunks {
		out = append(out, c...)
	}
	return out
}

// paletteThen is a paletted PNG header and its palette, followed by the given bytes.
func paletteThen(after ...[]byte) []byte {
	return pngOf(4, 4, 8, 3, 0, 0, 0, append([][]byte{pngChunk(nil, "PLTE", make([]byte, 6))}, after...)...)
}

// jpegHeight is the height of every made JPEG frame.
const jpegHeight = 6

// jpegOf is jpegFrame followed by the start of the pixels, which is as far as a header is read.
func jpegOf(marker, precision byte, width uint16, components []byte, before ...byte) []byte {
	return append(jpegFrame(marker, precision, width, components, before...), 0xff, 0xda, 0x00, 0x02)
}

// jpegFrame is a start of image, a frame of the given marker and fields, and before it whatever is given.
func jpegFrame(marker, precision byte, width uint16, components []byte, before ...byte) []byte {
	frame := []byte{precision}
	frame = binary.BigEndian.AppendUint16(frame, jpegHeight)
	frame = binary.BigEndian.AppendUint16(frame, width)
	frame = append(frame, byte((len(components)/3)&0xff))
	frame = append(frame, components...)
	out := append([]byte{0xff, 0xd8}, before...)
	out = append(out, 0xff, marker)
	out = binary.BigEndian.AppendUint16(out, uint16((len(frame)+2)&0xffff))
	return append(out, frame...)
}

func palettedImages(t *testing.T) (pngData, gifData []byte) {
	t.Helper()
	img := image.NewPaletted(image.Rect(0, 0, 5, 4), color.Palette{color.Black, color.White})
	var p, g bytes.Buffer
	if err := png.Encode(&p, img); err != nil {
		t.Fatal(err)
	}
	if err := gif.Encode(&g, img, nil); err != nil {
		t.Fatal(err)
	}
	return p.Bytes(), g.Bytes()
}

// rustHeaderCases is every header the two implementations must read alike.
func rustHeaderCases(t *testing.T) map[string][]byte {
	t.Helper()
	cases := wholeImageCases(t)
	maps.Copy(cases, pngHeaderCases(t))
	maps.Copy(cases, jpegHeaderCases())
	maps.Copy(cases, gifHeaderCases())
	return cases
}

func wholeImageCases(t *testing.T) map[string][]byte {
	t.Helper()
	pngData, jpegData, gifData := encoded(t, 4, 3)
	paletted, palettedGIF := palettedImages(t)
	var colourJPEG bytes.Buffer
	if err := jpeg.Encode(&colourJPEG, image.NewRGBA(image.Rect(0, 0, 40, 30)), nil); err != nil {
		t.Fatal(err)
	}
	return map[string][]byte{
		"png": pngData, "jpeg": jpegData, "gif": gifData, "png paletted": paletted, "gif paletted": palettedGIF,
		"jpeg colour": colourJPEG.Bytes(), "gif87a": append([]byte("GIF87a"), gifData[6:]...),
		"webp lossy": webp("VP8 ", vp8(8, 9)), "webp lossless": webp("VP8L", vp8l(10, 1)),
		"webp extended": webp("VP8X", vp8x(11, 12)), "webp at cap": webp("VP8X", vp8x(MaxSide, 3000)),
		"webp wide": webp("VP8X", vp8x(MaxSide+1, 1)), "webp many pixels": webp("VP8X", vp8x(MaxSide, MaxSide)),
		"webp lossy zero": webp("VP8 ", vp8(0, 9)), "webp unknown chunk": webp("ABCD", vp8(1, 1)),
		"webp lossy no code": webp("VP8 ", make([]byte, 10)), "webp too short": []byte("RIFF\x00\x00\x00\x00WEBPVP8 "),
		"riff but not webp": []byte("RIFF\x00\x00\x00\x00WAVEfmt \x00\x00\x00\x00"),
		"svg":               []byte(`<svg xmlns="http://www.w3.org/2000/svg"/>`), "empty": {},
	}
}

func pngHeaderCases(t *testing.T) map[string][]byte {
	t.Helper()
	pngData, _, _ := encoded(t, 3, 2)
	badCRC := slices.Clone(pngData[:33])
	badCRC[32] ^= 1
	return map[string][]byte{
		"png signature only": pngData[:8], "png cut in the header": pngData[:20], "png without checksum": pngData[:29],
		"png bad checksum": badCRC, "png header only": pngData[:33],
		"png zero width": pngOf(0, 10, 8, 0, 0, 0, 0), "png wide": pngOf(MaxSide+1, 10, 8, 0, 0, 0, 0),
		"png many pixels": pngOf(10000, 10000, 8, 0, 0, 0, 0), "png negative width": pngOf(1<<31, 1, 8, 0, 0, 0, 0),
		"png interlaced": pngOf(4, 4, 8, 0, 0, 0, 1), "png interlace 2": pngOf(4, 4, 8, 0, 0, 0, 2),
		"png compression 1": pngOf(4, 4, 8, 0, 1, 0, 0), "png filter 1": pngOf(4, 4, 8, 0, 0, 1, 0),
		"png depth 3": pngOf(4, 4, 3, 0, 0, 0, 0), "png rgb depth 4": pngOf(4, 4, 4, 2, 0, 0, 0),
		"png colour 1": pngOf(4, 4, 8, 1, 0, 0, 0), "png rgba 16": pngOf(4, 4, 16, 6, 0, 0, 0),
		"png palette missing":  pngOf(4, 4, 8, 3, 0, 0, 0),
		"png pixels first":     pngOf(4, 4, 8, 3, 0, 0, 0, pngChunk(nil, "IDAT", []byte{0})),
		"png palette":          pngOf(4, 4, 8, 3, 0, 0, 0, pngChunk(nil, "PLTE", make([]byte, 6))),
		"png palette trns":     paletteThen(pngChunk(nil, "tRNS", make([]byte, 2))),
		"png palette trns big": paletteThen(pngChunk(nil, "tRNS", make([]byte, 257))),
		"png palette pixels":   paletteThen(pngChunk(nil, "tEXt", []byte("a")), []byte{0, 0, 0, 9, 'I', 'D', 'A', 'T'}),
		"png palette twice":    paletteThen(pngChunk(nil, "PLTE", make([]byte, 6))),
		"png palette end":      paletteThen(pngChunk(nil, "IEND", nil)),
		"png trns first":       pngOf(4, 4, 8, 3, 0, 0, 0, pngChunk(nil, "tRNS", make([]byte, 2))),
		"png palette odd":      pngOf(4, 4, 8, 3, 0, 0, 0, pngChunk(nil, "PLTE", make([]byte, 7))),
		"png palette empty":    pngOf(4, 4, 8, 3, 0, 0, 0, pngChunk(nil, "PLTE", nil)),
		"png palette too long": pngOf(4, 4, 1, 3, 0, 0, 0, pngChunk(nil, "PLTE", make([]byte, 9))),
	}
}

func jpegHeaderCases() map[string][]byte {
	gray := []byte{1, 0x11, 0}
	colour := []byte{1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1}
	return map[string][]byte{
		"jpeg magic only":      {0xff, 0xd8, 0xff},
		"jpeg gray":            jpegOf(0xc0, 8, 7, gray),
		"jpeg extended":        jpegOf(0xc1, 8, 7, colour),
		"jpeg progressive":     jpegOf(0xc2, 8, 7, colour),
		"jpeg lossless":        jpegOf(0xc3, 8, 7, gray),
		"jpeg arithmetic":      jpegOf(0xc9, 8, 7, gray),
		"jpeg 12 bit":          jpegOf(0xc0, 12, 7, gray),
		"jpeg two components":  jpegOf(0xc0, 8, 7, []byte{1, 0x11, 0, 2, 0x11, 0}),
		"jpeg zero width":      jpegOf(0xc0, 8, 0, gray),
		"jpeg wide":            jpegOf(0xc0, 8, MaxSide+1, gray),
		"jpeg same id twice":   jpegOf(0xc0, 8, 7, []byte{1, 0x11, 0, 1, 0x11, 0, 3, 0x11, 0}),
		"jpeg no sampling":     jpegOf(0xc0, 8, 7, []byte{1, 0x00, 0}),
		"jpeg sampling 3":      jpegOf(0xc0, 8, 7, []byte{1, 0x31, 0}),
		"jpeg table 4":         jpegOf(0xc0, 8, 7, []byte{1, 0x11, 4}),
		"jpeg after a comment": jpegOf(0xc0, 8, 7, gray, 0xff, 0xfe, 0x00, 0x04, 'h', 'i'),
		"jpeg after fill":      jpegOf(0xc0, 8, 7, gray, 0xff, 0xff),
		"jpeg after stray":     jpegOf(0xc0, 8, 7, gray, 0x12, 0x34),
		"jpeg after restart":   jpegOf(0xc0, 8, 7, gray, 0xff, 0xd0),
		"jpeg pixels first":    jpegOf(0xc0, 8, 7, gray, 0xff, 0xda, 0x00, 0x02),
		"jpeg ended":           jpegOf(0xc0, 8, 7, gray, 0xff, 0xd9),
		"jpeg unknown marker":  jpegOf(0xc0, 8, 7, gray, 0xff, 0x02, 0x00, 0x02),
		"jpeg short length":    jpegOf(0xc0, 8, 7, gray, 0xff, 0xfe, 0x00, 0x01),
		"jpeg no scan":         jpegFrame(0xc0, 8, 7, gray),
		"jpeg jfif no scan":    jpegFrame(0xc0, 8, 7, gray, 0xff, 0xe0, 0x00, 0x07, 'J', 'F', 'I', 'F', 0),
		"jpeg two frames":      jpegOf(0xc0, 8, 7, gray, jpegFrame(0xc0, 8, 7, gray)[2:]...),
		"jpeg scan first":      {0xff, 0xd8, 0xff, 0xda, 0x00, 0x02},
		"jpeg cut segment":     jpegOf(0xc0, 8, 7, gray, 0xff, 0xdb, 0x40, 0x00),
		"jpeg four full":       jpegOf(0xc0, 8, 7, []byte{1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x22, 0}),
		"jpeg four uneven":     jpegOf(0xc0, 8, 7, []byte{1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x11, 0}),
		"jpeg four wide":       jpegOf(0xc0, 8, 7, []byte{1, 0x21, 0, 2, 0x11, 0, 3, 0x11, 0, 4, 0x21, 0}),
		"jpeg four chroma":     jpegOf(0xc0, 8, 7, []byte{1, 0x22, 0, 2, 0x22, 0, 3, 0x11, 0, 4, 0x22, 0}),
	}
}

func gifHeaderCases() map[string][]byte {
	screen := []byte("GIF89a\x02\x00\x03\x00")
	return map[string][]byte{
		"gif screen":       append(slices.Clone(screen), 0x00, 0, 0),
		"gif screen cut":   screen,
		"gif colour table": append(append(slices.Clone(screen), 0x80, 0, 0), make([]byte, 6)...),
		"gif table cut":    append(append(slices.Clone(screen), 0x80, 0, 0), make([]byte, 5)...),
		"gif zero":         []byte("GIF89a\x00\x00\x03\x00\x00\x00\x00"),
		"gif magic only":   []byte("GIF89a"),
	}
}

func rustVectors(t *testing.T) []byte {
	t.Helper()
	cases := rustHeaderCases(t)
	vectors := make([]headerVector, 0, len(cases))
	for _, name := range slices.Sorted(maps.Keys(cases)) {
		raw := cases[name]
		v := headerVector{Name: name, Raw: base64.StdEncoding.EncodeToString(raw)}
		info, err := Inspect(raw)
		switch {
		case errors.Is(err, ErrTooLarge):
			v.Refusal = "too_large"
		case errors.Is(err, ErrUnsupported):
			v.Refusal = "unsupported"
		case err != nil:
			t.Fatalf("%s: %v", name, err)
		default:
			v.Media, v.Width, v.Height = info.MediaType, info.Width, info.Height
		}
		vectors = append(vectors, v)
	}
	data, err := json.MarshalIndent(vectors, "", " ")
	if err != nil {
		t.Fatal(err)
	}
	return append(data, '\n')
}

// Regenerate with -update after a change of Inspect.
func TestVectorsForTheRustImagehdrPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := rustVectors(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(rustVectorFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(rustVectorFile)
	if err != nil {
		t.Fatal(err)
	}
	if diff := cmp.Diff(string(want), string(got)); diff != "" {
		t.Fatalf("stale vectors, run `go tool task test-pkg PKG='./internal/imagehdr/ -update' "+
			"RUN=TestVectorsForTheRustImagehdrPortAreCurrent` (-file +code):\n%s", diff)
	}
}

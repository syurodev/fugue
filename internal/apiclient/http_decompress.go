package apiclient

import (
	"bytes"
	"compress/flate"
	"compress/gzip"
	"compress/zlib"
	"errors"
	"fmt"
	"io"
	"strings"

	"github.com/andybalholm/brotli"
	"github.com/klauspost/compress/zstd"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const decompressionGraceBytes int64 = 4096

type countingReader struct {
	r io.Reader
	n int64
}

func (c *countingReader) Read(p []byte) (int, error) {
	n, err := c.r.Read(p)
	c.n += int64(n)
	if err == nil {
		return n, nil
	}
	if errors.Is(err, io.EOF) {
		return n, io.EOF
	}
	return n, fmt.Errorf("read compressed response: %w", err)
}

// boundedDecompressReader wraps a decompressed reader and enforces both a hard
// expansion ratio (MaxDecompressionRatio = 100) and an absolute byte cap.
type boundedDecompressReader struct {
	raw        *countingReader
	src        io.Reader
	closers    []io.Closer
	outBytes   int64
	maxBytes   int64
	maxRatio   int64
	compressed bool
}

func (b *boundedDecompressReader) Read(p []byte) (int, error) {
	n, err := b.src.Read(p)
	if n > 0 {
		if limitErr := b.recordBytes(int64(n)); limitErr != nil {
			return n, limitErr
		}
	}
	if err == nil {
		return n, nil
	}
	if errors.Is(err, io.EOF) {
		return n, io.EOF
	}
	return n, fmt.Errorf("decompress response: %w", err)
}

func (b *boundedDecompressReader) recordBytes(n int64) error {
	b.outBytes += n
	if b.outBytes > b.maxBytes {
		return errcode.New(errcode.APIClientDecompressionBomb, "response body exceeded maximum size limit")
	}
	if b.compressed && b.outBytes > decompressionGraceBytes {
		in := max(b.raw.n, 1)
		if b.outBytes > in*b.maxRatio {
			return errcode.New(errcode.APIClientDecompressionBomb, "response decompression ratio exceeded 100x limit")
		}
	}
	return nil
}

func (b *boundedDecompressReader) Close() error {
	for _, c := range b.closers {
		closeQuietly(c)
	}
	return nil
}

func openResponseDecoder(body io.ReadCloser, contentEncoding string, maxBytes int64) (io.ReadCloser, error) {
	if maxBytes <= 0 {
		maxBytes = DefaultMaxResponseBytes
	}
	enc := strings.ToLower(strings.TrimSpace(contentEncoding))
	if enc == "" || enc == "identity" {
		raw := &countingReader{r: body}
		return &boundedDecompressReader{
			raw:        raw,
			src:        raw,
			closers:    []io.Closer{body},
			maxBytes:   maxBytes,
			maxRatio:   MaxDecompressionRatio,
			compressed: false,
		}, nil
	}
	raw := &countingReader{r: body}
	dec, closer, err := newDecoderForEncoding(raw, enc)
	if err != nil {
		closeQuietly(body)
		return nil, err
	}
	closers := []io.Closer{body}
	if closer != nil {
		closers = append([]io.Closer{closer}, closers...)
	}
	return &boundedDecompressReader{
		raw:        raw,
		src:        dec,
		closers:    closers,
		maxBytes:   maxBytes,
		maxRatio:   MaxDecompressionRatio,
		compressed: true,
	}, nil
}

func newDecoderForEncoding(raw io.Reader, enc string) (io.Reader, io.Closer, error) {
	switch enc {
	case "gzip":
		zr, err := gzip.NewReader(raw)
		if err != nil {
			return nil, nil, errcode.New(errcode.APIClientInvalid, "invalid gzip response body")
		}
		return zr, zr, nil
	case "deflate":
		return newDeflateDecoder(raw)
	case "br":
		return brotli.NewReader(raw), nil, nil
	case "zstd":
		zr, err := zstd.NewReader(raw)
		if err != nil {
			return nil, nil, errcode.New(errcode.APIClientInvalid, "invalid zstd response body")
		}
		return zr, zr.IOReadCloser(), nil
	default:
		return nil, nil, errcode.New(errcode.APIClientInvalid, "unsupported content-encoding: "+enc)
	}
}

func newDeflateDecoder(raw io.Reader) (io.Reader, io.Closer, error) {
	var head [2]byte
	n, readErr := io.ReadFull(raw, head[:])
	_ = readErr // short or EOF body falls through to raw flate reader.
	combined := io.MultiReader(bytes.NewReader(head[:n]), raw)
	if n == 2 && (head[0]&0x0f) == 8 && (int(head[0])<<8|int(head[1]))%31 == 0 {
		zr, err := zlib.NewReader(combined)
		if err == nil {
			return zr, zr, nil
		}
	}
	fr := flate.NewReader(combined)
	return fr, fr, nil
}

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

const (
	decompressionGraceBytes int64 = 4096
	zstdMaxWindowBytes            = 8 << 20 // 8 MiB
)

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

// boundedDecompressReader wraps a response reader lazily and enforces both a
// hard expansion ratio (MaxDecompressionRatio = 100) for compressed bodies and
// an exact absolute byte cap (never returning bytes beyond maxBytes).
type boundedDecompressReader struct {
	body       io.ReadCloser
	raw        *countingReader
	enc        string
	src        io.Reader
	closer     io.Closer
	initDone   bool
	outBytes   int64
	maxBytes   int64
	maxRatio   int64
	compressed bool
}

func (b *boundedDecompressReader) ensureInit() (bool, error) {
	if b.initDone {
		return false, nil
	}
	b.initDone = true
	if !b.compressed {
		b.src = b.raw
		return false, nil
	}
	var peek [1]byte
	n, err := b.raw.Read(peek[:])
	if n == 0 && (err == nil || errors.Is(err, io.EOF)) {
		return true, nil
	}
	if n == 0 {
		return false, fmt.Errorf("read response header: %w", err)
	}
	combined := io.MultiReader(bytes.NewReader(peek[:n]), b.raw)
	dec, closer, derr := newDecoderForEncoding(combined, b.enc, b.maxBytes)
	if derr != nil {
		return false, derr
	}
	b.src = dec
	b.closer = closer
	return false, nil
}

func (b *boundedDecompressReader) Read(p []byte) (int, error) {
	empty, initErr := b.ensureInit()
	if initErr != nil {
		return 0, initErr
	}
	if empty {
		return 0, io.EOF
	}
	n, err := b.src.Read(p)
	if n > 0 {
		trimmed, limitErr := b.recordBytes(n)
		if limitErr != nil {
			return trimmed, limitErr
		}
		n = trimmed
	}
	if err == nil {
		return n, nil
	}
	if errors.Is(err, io.EOF) {
		return n, io.EOF
	}
	return n, fmt.Errorf("decompress response: %w", err)
}

func (b *boundedDecompressReader) recordBytes(n int) (int, error) {
	remain := b.maxBytes - b.outBytes
	if remain <= 0 {
		return 0, b.capError()
	}
	overCap := int64(n) > remain
	if overCap {
		n = int(remain)
	}
	b.outBytes += int64(n)
	if overCap {
		return n, b.capError()
	}
	if b.compressed && b.outBytes > decompressionGraceBytes {
		in := max(b.raw.n, 1)
		if b.outBytes > in*b.maxRatio {
			return n, errcode.New(errcode.APIClientDecompressionBomb, "response decompression ratio exceeded 100x limit")
		}
	}
	return n, nil
}

func (b *boundedDecompressReader) capError() error {
	if b.compressed {
		return errcode.New(errcode.APIClientDecompressionBomb, "response body exceeded maximum size limit")
	}
	return errcode.New(errcode.APIClientLimitExceeded, "response body exceeded maximum size limit")
}

func (b *boundedDecompressReader) Close() error {
	closeQuietly(b.closer)
	closeQuietly(b.body)
	return nil
}

func openResponseDecoder(body io.ReadCloser, contentEncoding string, maxBytes int64) (io.ReadCloser, error) {
	if maxBytes <= 0 {
		maxBytes = DefaultMaxResponseBytes
	}
	enc := strings.ToLower(strings.TrimSpace(contentEncoding))
	switch enc {
	case "", "identity":
		return &boundedDecompressReader{
			body:       body,
			raw:        &countingReader{r: body},
			maxBytes:   maxBytes,
			maxRatio:   MaxDecompressionRatio,
			compressed: false,
		}, nil
	case "gzip", "deflate", "br", "zstd":
		return &boundedDecompressReader{
			body:       body,
			raw:        &countingReader{r: body},
			enc:        enc,
			maxBytes:   maxBytes,
			maxRatio:   MaxDecompressionRatio,
			compressed: true,
		}, nil
	default:
		closeQuietly(body)
		return nil, errcode.New(errcode.APIClientInvalid, "unsupported content-encoding: "+enc)
	}
}

func newDecoderForEncoding(raw io.Reader, enc string, maxBytes int64) (io.Reader, io.Closer, error) {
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
		zr, err := zstd.NewReader(
			raw,
			zstd.WithDecoderConcurrency(1),
			zstd.WithDecoderLowmem(true),
			zstd.WithDecoderMaxWindow(zstdMaxWindowBytes),
			zstd.WithDecoderMaxMemory(uint64(maxBytes)), // #nosec G115 -- maxBytes is validated > 0.
		)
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
	if readErr != nil && !errors.Is(readErr, io.EOF) && !errors.Is(readErr, io.ErrUnexpectedEOF) {
		return nil, nil, errcode.Wrap(errcode.APIClientInvalid, "read deflate header", readErr)
	}
	if n == 2 && (head[0]&0x0f) == 8 && (int(head[0])<<8|int(head[1]))%31 == 0 {
		zlibSrc := io.MultiReader(bytes.NewReader(head[:n]), raw)
		zr, err := zlib.NewReader(zlibSrc)
		if err == nil {
			return zr, zr, nil
		}
	}
	flateSrc := io.MultiReader(bytes.NewReader(head[:n]), raw)
	fr := flate.NewReader(flateSrc)
	return fr, fr, nil
}

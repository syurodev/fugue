package process

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"sync/atomic"
)

const (
	// MaxFrameSize is the hard 8 MiB limit on a single line frame per vendor-runtime §8.
	MaxFrameSize = 8 * 1024 * 1024

	defaultReadChunkSize = 64 * 1024
)

// LineReader reads continuous line-based frames from an io.Reader.
// Frames exceeding maxFrameSize cause ReadLine to return ErrFrameTooLarge
// without allocating unbounded memory.
type LineReader struct {
	r            io.Reader
	maxFrameSize int
	buf          []byte
	bufRead      int
	bufEnd       int
	line         bytes.Buffer
	eof          bool
	frames       atomic.Int64
	onFrame      func([]byte)
}

// SetOnFrame registers a callback invoked for each complete frame returned by ReadLine.
func (lr *LineReader) SetOnFrame(fn func([]byte)) {
	lr.onFrame = fn
}

// Frames returns the number of complete line frames returned by ReadLine.
func (lr *LineReader) Frames() int64 {
	return lr.frames.Load()
}

// NewLineReader creates a LineReader with a maximum frame size cap.
func NewLineReader(r io.Reader, maxFrameSize int) *LineReader {
	return &LineReader{
		r:            r,
		maxFrameSize: maxFrameSize,
		buf:          make([]byte, defaultReadChunkSize),
	}
}

// ReadLine returns the next line frame without trailing \r or \n.
// It returns io.EOF only when no more bytes remain and the stream has ended.
// If a line exceeds maxFrameSize before a newline, it returns ErrFrameTooLarge.
func (lr *LineReader) ReadLine() ([]byte, error) {
	lr.line.Reset()

	for {
		if frame, found, err := lr.consumeBuffered(); err != nil {
			return nil, err
		} else if found {
			lr.recordFrame(frame)
			return frame, nil
		}

		if lr.eof {
			frame, err := lr.drainFinalFrame()
			if err == nil {
				lr.recordFrame(frame)
			}
			return frame, err
		}

		if err := lr.readMore(); err != nil {
			return nil, err
		}
	}
}

// ReadN returns the next n bytes of the stream, buffered bytes first, for a
// payload whose length an earlier line announced (an LSP Content-Length body).
// n above the frame limit fails with ErrFrameTooLarge before anything is
// allocated or read; a stream that ends first fails with io.ErrUnexpectedEOF.
func (lr *LineReader) ReadN(n int) ([]byte, error) {
	if n < 0 || n > lr.maxFrameSize {
		return nil, ErrFrameTooLarge
	}
	out := make([]byte, 0, min(n, defaultReadChunkSize))
	for len(out) < n {
		if lr.bufRead < lr.bufEnd {
			take := min(n-len(out), lr.bufEnd-lr.bufRead)
			out = append(out, lr.buf[lr.bufRead:lr.bufRead+take]...)
			lr.bufRead += take
			continue
		}
		if lr.eof {
			return nil, io.ErrUnexpectedEOF
		}
		if err := lr.readMore(); err != nil {
			return nil, err
		}
	}
	return out, nil
}

func (lr *LineReader) recordFrame(frame []byte) {
	lr.frames.Add(1)
	if lr.onFrame != nil {
		lr.onFrame(frame)
	}
}

func (lr *LineReader) consumeBuffered() ([]byte, bool, error) {
	if lr.bufRead >= lr.bufEnd {
		return nil, false, nil
	}

	idx := bytes.IndexByte(lr.buf[lr.bufRead:lr.bufEnd], '\n')
	if idx >= 0 {
		chunk := lr.buf[lr.bufRead : lr.bufRead+idx]
		if lr.line.Len()+len(chunk) > lr.maxFrameSize {
			return nil, false, ErrFrameTooLarge
		}
		lr.line.Write(chunk)
		lr.bufRead += idx + 1 // skip newline
		return finalizeFrame(lr.line.Bytes()), true, nil
	}

	chunk := lr.buf[lr.bufRead:lr.bufEnd]
	if lr.line.Len()+len(chunk) > lr.maxFrameSize {
		return nil, false, ErrFrameTooLarge
	}
	lr.line.Write(chunk)
	lr.bufRead = lr.bufEnd
	return nil, false, nil
}

func (lr *LineReader) drainFinalFrame() ([]byte, error) {
	if lr.line.Len() > 0 {
		frame := finalizeFrame(lr.line.Bytes())
		lr.line.Reset()
		return frame, nil
	}
	return nil, io.EOF
}

func (lr *LineReader) readMore() error {
	n, err := lr.r.Read(lr.buf)
	lr.bufRead = 0
	lr.bufEnd = n

	if err == nil {
		return nil
	}
	if !errors.Is(err, io.EOF) {
		return fmt.Errorf("read stream: %w", err)
	}
	lr.eof = true
	return lr.closeUnderlying()
}

func (lr *LineReader) closeUnderlying() error {
	if closer, ok := lr.r.(io.Closer); ok {
		if err := closer.Close(); err != nil {
			return fmt.Errorf("close stream: %w", err)
		}
	}
	return nil
}

func finalizeFrame(b []byte) []byte {
	if len(b) > 0 && b[len(b)-1] == '\r' {
		b = b[:len(b)-1]
	}
	out := make([]byte, len(b))
	copy(out, b)
	return out
}

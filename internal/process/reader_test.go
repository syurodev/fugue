package process

import (
	"bytes"
	"errors"
	"io"
	"testing"
)

func TestLineReaderFailsOnFrameTooLarge(t *testing.T) {
	t.Parallel()

	t.Run("normal frames and distinct EOF", func(t *testing.T) {
		t.Parallel()

		input := []byte("{\"type\":\"init\"}\n{\"type\":\"delta\",\"content\":\"hi\"}\r\n{\"type\":\"done\"}\n")
		lr := NewLineReader(bytes.NewReader(input), MaxFrameSize)

		line1, err := lr.ReadLine()
		if err != nil || string(line1) != "{\"type\":\"init\"}" {
			t.Fatalf("line1: got %q, err %v", string(line1), err)
		}

		line2, err := lr.ReadLine()
		if err != nil || string(line2) != "{\"type\":\"delta\",\"content\":\"hi\"}" {
			t.Fatalf("line2: got %q, err %v", string(line2), err)
		}

		line3, err := lr.ReadLine()
		if err != nil || string(line3) != "{\"type\":\"done\"}" {
			t.Fatalf("line3: got %q, err %v", string(line3), err)
		}

		line4, err := lr.ReadLine()
		if !errors.Is(err, io.EOF) {
			t.Fatalf("expected io.EOF on completed stream, got line=%q, err=%v", string(line4), err)
		}
	})

	t.Run("frame exceeding 8 MiB limit fails typed", func(t *testing.T) {
		t.Parallel()

		// Stream starts with a line exceeding 8 MiB by 1024 bytes
		hugeLine := bytes.Repeat([]byte("B"), MaxFrameSize+1024)
		hugeLine = append(hugeLine, '\n')

		lr := NewLineReader(bytes.NewReader(hugeLine), MaxFrameSize)
		_, err := lr.ReadLine()
		if !errors.Is(err, ErrFrameTooLarge) {
			t.Fatalf("expected ErrFrameTooLarge for line over 8 MiB, got %v", err)
		}
	})

	t.Run("bounded memory on massive line", func(t *testing.T) {
		t.Parallel()

		// An endless stream of bytes without newline
		infiniteBytes := bytes.NewReader(bytes.Repeat([]byte("Z"), 20*1024*1024))
		lr := NewLineReader(infiniteBytes, MaxFrameSize)

		_, err := lr.ReadLine()
		if !errors.Is(err, ErrFrameTooLarge) {
			t.Fatalf("expected ErrFrameTooLarge, got %v", err)
		}
	})
}

func TestLineReaderReadNFollowsALine(t *testing.T) {
	t.Parallel()

	lr := NewLineReader(bytes.NewReader([]byte("Content-Length: 5\r\n\r\nhelloNEXT\n")), MaxFrameSize)
	if line, err := lr.ReadLine(); err != nil || string(line) != "Content-Length: 5" {
		t.Fatalf("header: %q, %v", line, err)
	}
	if line, err := lr.ReadLine(); err != nil || len(line) != 0 {
		t.Fatalf("blank: %q, %v", line, err)
	}
	body, err := lr.ReadN(5)
	if err != nil || string(body) != "hello" {
		t.Fatalf("body: %q, %v", body, err)
	}
	if line, err := lr.ReadLine(); err != nil || string(line) != "NEXT" {
		t.Fatalf("after body: %q, %v", line, err)
	}
}

func TestLineReaderReadNLimits(t *testing.T) {
	t.Parallel()

	lr := NewLineReader(bytes.NewReader([]byte("abc")), 4)
	if _, err := lr.ReadN(5); !errors.Is(err, ErrFrameTooLarge) {
		t.Fatalf("over the limit: want ErrFrameTooLarge, got %v", err)
	}
	if _, err := lr.ReadN(-1); !errors.Is(err, ErrFrameTooLarge) {
		t.Fatalf("negative: want ErrFrameTooLarge, got %v", err)
	}
	if _, err := lr.ReadN(4); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("short stream: want io.ErrUnexpectedEOF, got %v", err)
	}
	if _, err := lr.ReadN(1); !errors.Is(err, io.ErrUnexpectedEOF) {
		t.Fatalf("after EOF: want io.ErrUnexpectedEOF, got %v", err)
	}
}

func TestLineReaderReadNAcrossChunks(t *testing.T) {
	t.Parallel()

	payload := bytes.Repeat([]byte("x"), defaultReadChunkSize*2+7)
	lr := NewLineReader(bytes.NewReader(payload), MaxFrameSize)
	got, err := lr.ReadN(len(payload))
	if err != nil || !bytes.Equal(got, payload) {
		t.Fatalf("multi-chunk read: len %d, %v", len(got), err)
	}
}

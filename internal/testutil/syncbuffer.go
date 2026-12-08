package testutil

import (
	"bytes"
	"fmt"
	"sync"
)

// SyncBuffer is a bytes.Buffer that is safe for concurrent use: the one sink
// for a log or output a test asserts on while a goroutine (a supervised
// service, a process pump) may still write to it. A bare bytes.Buffer handed
// to slog.New and read by the test is a data race that fails every parallel
// test of the package under -race (FUG-235). The zero value is ready; use it
// by pointer.
type SyncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

// Write appends p; it never fails.
func (b *SyncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	n, err := b.buf.Write(p)
	if err != nil {
		return n, fmt.Errorf("buffer the write: %w", err)
	}
	return n, nil
}

// String returns everything written so far.
func (b *SyncBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

// Len returns the number of bytes written so far.
func (b *SyncBuffer) Len() int {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Len()
}

// Reset discards what was written.
func (b *SyncBuffer) Reset() {
	b.mu.Lock()
	defer b.mu.Unlock()
	b.buf.Reset()
}

//go:build unix

package workspace

import (
	"path/filepath"
	"syscall"
	"testing"
)

// TestReadLocalFileRefusesAFIFO pins that a named pipe is refused without
// blocking: opening one with no writer would hang the host goroutine.
func TestReadLocalFileRefusesAFIFO(t *testing.T) {
	t.Parallel()
	f := newFileReadFixture(t)
	pipe := filepath.Join(f.root, "pipe")
	if err := syscall.Mkfifo(pipe, 0o600); err != nil {
		t.Fatalf("make the fifo: %v", err)
	}
	if _, code := f.readLocal(t, pipe, 0, 0); code != ErrFileNotFound {
		t.Fatalf("ReadLocalFile(fifo) code = %q, want %q", code, ErrFileNotFound)
	}
}

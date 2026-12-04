//go:build unix

package workspace

import (
	"path/filepath"
	"syscall"
	"testing"
)

// TestHAE16ReadLocalImageRefusesAFIFO proves a named pipe in the temp zone is
// refused before it is opened: opening a FIFO with no writer would block the
// host goroutine.
func TestHAE16ReadLocalImageRefusesAFIFO(t *testing.T) {
	t.Parallel()
	f := newImageFixture(t)
	fifo := filepath.Join(f.ostmp, "pipe.png")
	if err := syscall.Mkfifo(fifo, 0o600); err != nil {
		t.Fatalf("make the fifo: %v", err)
	}
	if _, code := f.read(t, fifo); code != ErrImageNotFound {
		t.Fatalf("fifo: code %q", code)
	}
}

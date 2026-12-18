//go:build unix

package main

import (
	"syscall"
	"testing"
)

// TestDetachWithCallsSetsidOnceAndIgnoresItsFailure pins that an app-started
// host asks for its own session, and that EPERM (already a leader) is not fatal.
func TestDetachWithCallsSetsidOnceAndIgnoresItsFailure(t *testing.T) {
	t.Parallel()
	calls := 0
	detachWith(func() (int, error) {
		calls++
		return -1, syscall.EPERM
	})
	if calls != 1 {
		t.Fatalf("setsid called %d times, want 1", calls)
	}
}

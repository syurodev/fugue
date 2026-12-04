//go:build unix

package workspace

import (
	"os"
	"syscall"
)

// imageOpenFlags refuse a final symlink and never block on a FIFO or device
// whose other end is absent; the stat of the opened file then refuses it.
const imageOpenFlags = os.O_RDONLY | syscall.O_NONBLOCK | syscall.O_NOFOLLOW

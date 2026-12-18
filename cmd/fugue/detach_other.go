//go:build !unix

package main

import "log/slog"

// detachFromTerminal has nothing to do where there is no POSIX session model.
func detachFromTerminal() {
	slog.Debug("no session model on this platform; the host stays in its launcher's session")
}

//go:build unix

package main

import "syscall"

// detachFromTerminal makes a host started by an app (serve --app-idle-grace)
// leave the controlling terminal of whatever launched the app, so a terminal
// launch does not hand the host the terminal's job control and signals.
func detachFromTerminal() {
	detachWith(syscall.Setsid)
}

// detachWith runs setsid. It fails with EPERM when the process already leads
// a session or a process group (the Electron app starts the host detached);
// that case already has no terminal, so the failure is deliberately dropped.
func detachWith(setsid func() (int, error)) {
	if _, err := setsid(); err != nil {
		return
	}
}

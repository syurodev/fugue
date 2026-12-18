//go:build !unix

package main

// detachFromTerminal does nothing where there is no POSIX session model.
func detachFromTerminal() {}

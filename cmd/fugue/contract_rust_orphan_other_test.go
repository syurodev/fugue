//go:build unix && !linux

package main

import "os"

// contractDetachOwn has no test here that runs it: only Linux hosts adopt.
func contractDetachOwn(string) { os.Exit(1) }

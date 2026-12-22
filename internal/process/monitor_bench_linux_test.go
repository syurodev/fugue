//go:build linux

package process

import "testing"

// The idle cost of the shared sweep is ten times a second the fork count
// alone when nothing was forked, and the fork count plus the listing otherwise. The scan is what a
// peer check or a stop costs.
func BenchmarkProcessTableScan(b *testing.B) {
	scanner := newProcfsScanner("")
	for b.Loop() {
		if _, err := scanner.scan(); err != nil {
			b.Fatal(err)
		}
	}
}

func BenchmarkProcessTableSweepListing(b *testing.B) {
	w := &procfsSweeper{source: newProcfsScanner("")}
	for b.Loop() {
		w.quiet = false
		if _, err := w.sweep(false); err != nil {
			b.Fatal(err)
		}
	}
}

// BenchmarkProcessTableForkCount is the whole cost of a tick after which
// nothing was forked.
func BenchmarkProcessTableForkCount(b *testing.B) {
	scanner := newProcfsScanner("")
	for b.Loop() {
		if _, ok := scanner.forks(); !ok {
			b.Fatal("no fork count")
		}
	}
}

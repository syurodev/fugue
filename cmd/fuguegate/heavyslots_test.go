package main

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// Two slots: beside one holder a command runs at once, and beside two it waits
// until either is free.
func TestExclusiveRunsTwoSideBySide(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	marker := filepath.Join(dir, "ran")
	_, releaseFirst := holdLock(t, dir)

	// The second runs until its input ends.
	stdin, end, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	second, secondLines := exclusiveOf(t, "2", stdin, dir, "--", "sh", "-c", "echo started; exec cat")
	closeWithError(t, stdin)
	if line, err := secondLines.ReadString('\n'); err != nil || !strings.Contains(line, "started") {
		t.Fatalf("output = %q, %v; a command waited beside a free slot", line, err)
	}
	third, thirdLines := exclusiveOf(t, "2", nil, dir, "--", "sh", "-c", "echo started; touch "+marker)
	if line, err := thirdLines.ReadString('\n'); err != nil || !strings.Contains(line, waitAnnouncement) {
		t.Fatalf("output = %q, %v; a third command did not wait", line, err)
	}
	if _, err := os.Stat(marker); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("a third command ran while both slots were held: %v", err)
	}

	if err := releaseFirst(); err != nil {
		t.Fatalf("holder did not exit cleanly: %v", err)
	}
	if line, err := thirdLines.ReadString('\n'); err != nil || !strings.Contains(line, "started") {
		t.Fatalf("output = %q, %v; the freed slot was not taken", line, err)
	}
	if err := third.Wait(); err != nil {
		t.Fatalf("the third command did not complete: %v", err)
	}
	closeWithError(t, end)
	if err := second.Wait(); err != nil {
		t.Fatalf("the second command did not complete: %v", err)
	}
}

// Only a machine known to have the memory gets a second slot.
func TestSlotsForTheMemoryOfTheMachine(t *testing.T) {
	t.Parallel()
	for meminfo, want := range map[string]int{
		"MemTotal:       32539384 kB\nMemFree: 1 kB\n":  2,
		"MemFree: 99999999 kB\nMemTotal: 24117248 kB\n": 2,
		"MemTotal:       24117247 kB\n":                 1,
		"MemTotal:       18874368 kB\n":                 1,
		"MemTotal:       99999999 MB\n":                 1,
		"MemTotal:       lots kB\n":                     1,
		"MemFree:        99999999 kB\n":                 1,
		"":                                              1,
	} {
		if got := slotsFor(strings.NewReader(meminfo)); got != want {
			t.Errorf("%q gives %d slots, want %d", meminfo, got, want)
		}
	}
}

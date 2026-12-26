package main

import (
	"bufio"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strconv"
	"strings"
)

const (
	// twoSlotKiB is the memory from which two heavy commands fit side by side:
	// one peaks at 3.2-4.4 GB per process and starts several (quality-gates §6).
	// A machine sold as 24 GB reports a little less.
	twoSlotKiB = 23 << 20
	// memInfoPath is where Linux reports its memory. Elsewhere it is missing, and
	// the machine keeps one slot.
	memInfoPath = "/proc/meminfo"
	// maxSlots bounds -slots.
	maxSlots = 2
)

// slotCount is the number of slots for the value of -slots.
func slotCount(asked int) (int, error) {
	if asked < 0 || asked > maxSlots {
		return 0, fmt.Errorf("%w: -slots is 0 (by the machine's memory) to %d", ErrUsage, maxSlots)
	}
	if asked == 0 {
		return machineSlots(), nil
	}
	return asked, nil
}

// machineSlots is how many heavy commands this machine runs at a time.
func machineSlots() int {
	file, err := os.Open(memInfoPath)
	if err != nil {
		return 1
	}
	slots := slotsFor(file)
	if err := file.Close(); err != nil {
		return 1
	}
	return slots
}

// slotsFor reads the total memory in meminfo. What cannot be read is one slot.
func slotsFor(meminfo io.Reader) int {
	lines := bufio.NewScanner(meminfo)
	for lines.Scan() {
		fields := strings.Fields(lines.Text())
		if len(fields) != 3 || fields[0] != "MemTotal:" || fields[2] != "kB" {
			continue
		}
		if total, err := strconv.ParseInt(fields[1], 10, 64); err == nil && total >= twoSlotKiB {
			return maxSlots
		}
		return 1
	}
	return 1
}

// heavyLock bundles the open root and the lock file of each slot inside it, so
// all close together when the lock is released.
type heavyLock struct {
	root  *os.Root
	files []*os.File
}

// slotName is the lock file of a slot. The first keeps the name it had when
// there was one slot, so that a worktree with an older gate still counts.
func slotName(slot int) string {
	if slot == 0 {
		return heavyLockName
	}
	return fmt.Sprintf("heavy-%d.lock", slot+1)
}

// openHeavyLock opens, creating them if needed, the directory and the lock file
// of each slot inside it. A file is never unlinked, so concurrent creators race
// onto the same inode instead of onto two.
func openHeavyLock(dir string, slots int) (*heavyLock, string, error) {
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return nil, "", fmt.Errorf("%w: create %s: %w", ErrHeavyLock, dir, err)
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, "", fmt.Errorf("%w: open %s: %w", ErrHeavyLock, dir, err)
	}
	lock := &heavyLock{root: root}
	for slot := range slots {
		file, err := root.OpenFile(slotName(slot), os.O_RDWR|os.O_CREATE, 0o600)
		if err != nil {
			return nil, "", errors.Join(fmt.Errorf("%w: open %s: %w", ErrHeavyLock, dir, err), lock.release())
		}
		lock.files = append(lock.files, file)
	}
	return lock, filepath.Join(dir, heavyLockName), nil
}

// try takes the first free slot and reports whether all are held.
func (l *heavyLock) try() (busy bool, err error) {
	for _, file := range l.files {
		if busy, err := tryLock(file); err != nil || !busy {
			return false, err
		}
	}
	return true, nil
}

// release closes the lock files and their root, dropping the flock.
func (l *heavyLock) release() error {
	errs := make([]error, 0, len(l.files)+1)
	for _, file := range l.files {
		errs = append(errs, file.Close())
	}
	return errors.Join(append(errs, l.root.Close())...)
}

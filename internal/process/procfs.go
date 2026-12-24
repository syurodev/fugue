//go:build unix

package process

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"strconv"
	"strings"
	"sync"
	"syscall"

	"golang.org/x/sys/unix"
)

// procStatBufferSize holds a whole /proc/<pid>/stat line: 52 numeric fields and
// a comm of at most 64 bytes.
const procStatBufferSize = 4096

// procfsScanner implements procTableSource over a Linux /proc directory. It
// opens each stat file relative to one directory descriptor, because the scan
// runs several times a second and resolving a root per process tripled it.
type procfsScanner struct {
	procRoot string

	mu     sync.Mutex
	bootID string
}

func newProcfsScanner(procRoot string) *procfsScanner {
	if procRoot == "" {
		procRoot = defaultProcRoot
	}
	return &procfsScanner{procRoot: procRoot}
}

func (s *procfsScanner) tableID() string { return s.procRoot }

func (s *procfsScanner) newSweeper() sweeper { return &procfsSweeper{source: s} }

func (s *procfsScanner) readBootID() (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.bootID != "" {
		return s.bootID, nil
	}
	data, err := readRootFile(s.procRoot, "sys/kernel/random/boot_id")
	if err != nil {
		return "", fmt.Errorf("read boot_id: %w", err)
	}
	s.bootID = strings.TrimSpace(string(data))
	return s.bootID, nil
}

func (s *procfsScanner) startToken(pid int) (string, error) {
	if pid <= 1 {
		return "", fmt.Errorf("%w: invalid pid %d", ErrIdentityMismatch, pid)
	}
	bootID, err := s.readBootID()
	if err != nil {
		// The cause is dropped: a missing boot_id file must not read as a
		// process that does not exist.
		return "", fmt.Errorf("%w: %w", ErrIdentityMismatch, errProcUnreadable)
	}
	data, err := readRootFile(s.procRoot, strconv.Itoa(pid)+"/stat")
	if err != nil {
		return "", fmt.Errorf("%w: %w", ErrIdentityMismatch, err)
	}
	entry, err := parseProcStat(string(data), bootID)
	if err != nil {
		return "", err
	}
	return entry.startToken, nil
}

// procfsListing is one open view of the process directory.
type procfsListing struct {
	dir    *os.File
	bootID string
	pids   []int
	buf    []byte
}

func (s *procfsScanner) list() (*procfsListing, error) {
	bootID, err := s.readBootID()
	if err != nil {
		return nil, err
	}
	dir, err := os.Open(s.procRoot)
	if err != nil {
		return nil, fmt.Errorf("open %s: %w", s.procRoot, err)
	}
	names, err := dir.Readdirnames(-1)
	if err != nil {
		closeQuietly(dir)
		return nil, fmt.Errorf("readdir %s: %w", s.procRoot, err)
	}
	pids := make([]int, 0, len(names))
	for _, name := range names {
		if pid, convErr := strconv.Atoi(name); convErr == nil && pid > 1 {
			pids = append(pids, pid)
		}
	}
	return &procfsListing{dir: dir, bootID: bootID, pids: pids, buf: make([]byte, procStatBufferSize)}, nil
}

// read returns the entry of one listed process. ok is false for a process that
// is gone, a zombie or hidden from this user. Any other failure is an error:
// taking it for an exit would report a live tree as empty.
func (l *procfsListing) read(pid int) (entry procEntry, ok bool, err error) {
	fd, err := unix.Openat(int(l.dir.Fd()), strconv.Itoa(pid)+"/stat", unix.O_RDONLY|unix.O_CLOEXEC, 0)
	if err != nil {
		return procEntry{}, false, statReadError(pid, err)
	}
	n, err := unix.Read(fd, l.buf)
	if closeErr := unix.Close(fd); err == nil {
		err = closeErr
	}
	if err != nil {
		return procEntry{}, false, statReadError(pid, err)
	}
	// A line that does not parse as a live process is a zombie or an exit.
	entry, perr := parseProcStat(string(l.buf[:n]), l.bootID)
	return entry, perr == nil, nil
}

func statReadError(pid int, err error) error {
	if errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission) ||
		errors.Is(err, syscall.ESRCH) || errors.Is(err, syscall.ENOTDIR) {
		return nil
	}
	return fmt.Errorf("read stat of pid %d: %w", pid, err)
}

func (s *procfsScanner) scan() ([]procEntry, error) {
	listing, err := s.list()
	if err != nil {
		return nil, err
	}
	defer closeQuietly(listing.dir)
	out := make([]procEntry, 0, len(listing.pids))
	for _, pid := range listing.pids {
		entry, ok, err := listing.read(pid)
		if err != nil {
			return nil, err
		}
		if ok {
			out = append(out, entry)
		}
	}
	return out, nil
}

// forks reads how many processes and threads were ever created on this boot.
// The kernel counts one after it is visible in the listing, so an unchanged
// count means the listing holds nothing new.
func (s *procfsScanner) forks() (uint64, bool) {
	data, err := readRootFile(s.procRoot, "stat")
	if err != nil {
		return 0, false
	}
	_, rest, found := bytes.Cut(data, []byte("\nprocesses "))
	if !found {
		return 0, false
	}
	count, _, _ := bytes.Cut(rest, []byte("\n"))
	n, err := strconv.ParseUint(string(count), 10, 64)
	return n, err == nil
}

// procfsSweeper is the periodic read of one /proc. Listing the directory costs
// a tenth of reading every stat file, so it reads only the processes it has not
// settled yet. That is sound for discovering descendants: a settled process
// that is not one of them cannot become one, because a process is only ever
// re-parented to an ancestor, and the kernel reuses a pid only after going
// round the whole pid space. Everything that answers a question about a tree
// (the peer check, stop, the empty check) reads the whole table instead.
//
// With everything settled and no fork since, there is nothing to discover and
// the listing is skipped too.
type procfsSweeper struct {
	source *procfsScanner
	seen   map[int]bool
	// forked is the fork count taken before the last listing, and quiet that
	// this listing left nothing to read again.
	forked uint64
	quiet  bool
}

func (w *procfsSweeper) sweep(reread bool) (sweepResult, error) {
	// Forgotten before the listing, so a sweep that fails does not lose the
	// request.
	if reread {
		w.seen, w.quiet = nil, false
	}
	// Counted before the listing: a fork during it is read next time.
	forked, counted := w.source.forks()
	if counted && w.quiet && forked == w.forked {
		return sweepResult{unchanged: true}, nil
	}
	listing, err := w.source.list()
	if err != nil {
		return sweepResult{}, err
	}
	defer closeQuietly(listing.dir)
	next := make(map[int]bool, len(listing.pids))
	res := sweepResult{listed: make(map[int]bool, len(listing.pids))}
	unread := false
	for _, pid := range listing.pids {
		res.listed[pid] = true
		if w.seen[pid] {
			next[pid] = true
			continue
		}
		// An unreadable process stays unsettled and is read again.
		entry, ok, err := listing.read(pid)
		if err != nil {
			unread = true
		} else if ok {
			res.entries = append(res.entries, entry)
		}
	}
	settle(next, res.entries)
	w.seen, w.forked, w.quiet = next, forked, !unread
	for _, e := range res.entries {
		if !next[e.pid] {
			w.quiet = false
		}
	}
	return res, nil
}

// settle marks the entries whose parent is settled, all the way down. Any other
// is read again: its parent may turn out to be a descendant on a later sweep,
// and then so is it.
func settle(settled map[int]bool, entries []procEntry) {
	for grew := true; grew; {
		grew = false
		for _, e := range entries {
			if !settled[e.pid] && (e.ppid <= 1 || settled[e.ppid]) {
				settled[e.pid] = true
				grew = true
			}
		}
	}
}

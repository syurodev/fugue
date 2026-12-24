//go:build unix

package process

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

// maxScopeCgroups bounds the walk of the cgroups a vendor tree nests in its
// scope. A larger tree is unreadable, which fails closed.
const maxScopeCgroups = 4096

// empty reports whether no process is left in the scope or below it. It asks
// cgroup.events, whose populated count covers nested cgroups, and lists the
// processes only when that cannot be read.
func (c *cgroupScope) empty() (bool, error) {
	events, err := readRootFile(c.dirPath, "cgroup.events")
	if err == nil {
		return isCgroupEventsUnpopulated(string(events)), nil
	}
	pids, err := c.readProcs()
	return err == nil && len(pids) == 0, err
}

// readProcs lists the processes of the scope and of every cgroup nested in it:
// cgroup.procs names only the direct members. With an error it still returns
// what it could list.
func (c *cgroupScope) readProcs() ([]int, error) {
	pids, err := walkCgroupProcs(os.DirFS(c.dirPath))
	if err != nil {
		return pids, fmt.Errorf("list the processes of %s: %w", c.unitName, err)
	}
	return pids, nil
}

func walkCgroupProcs(tree fs.FS) ([]int, error) {
	var pids []int
	var unread error
	visited := 0
	walkErr := fs.WalkDir(tree, ".", func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			if !cgroupRemoved(err) {
				unread = err
			}
			return fs.SkipDir
		}
		if !d.IsDir() {
			return nil
		}
		if visited++; visited > maxScopeCgroups {
			unread = fmt.Errorf("%w: more than %d cgroups", ErrIdentityMismatch, maxScopeCgroups)
			return fs.SkipAll
		}
		own, err := directProcs(tree, p)
		pids = append(pids, own...)
		// A threaded cgroup cannot list its members: the cgroup above it
		// that heads the thread tree lists them.
		if err != nil && (p == "." || !errors.Is(err, syscall.EOPNOTSUPP)) {
			unread = err
		}
		return nil
	})
	return pids, errors.Join(walkErr, unread)
}

func directProcs(tree fs.FS, dir string) ([]int, error) {
	data, err := fs.ReadFile(tree, path.Join(dir, "cgroup.procs"))
	if err != nil {
		if cgroupRemoved(err) {
			return nil, nil
		}
		return nil, fmt.Errorf("read cgroup.procs: %w", err)
	}
	pids, ok := parseCgroupProcs(string(data))
	if !ok {
		return nil, fmt.Errorf("%w: malformed cgroup.procs in %s", ErrStartFailed, dir)
	}
	return pids, nil
}

// holds reports whether pid runs in the scope or below it, as the kernel says
// for that one process. It lists nothing, so no other cgroup of the tree can
// make the answer fail.
func (c *cgroupScope) holds(pid int) (bool, error) {
	data, err := readRootFile(c.procRoot, strconv.Itoa(pid)+"/cgroup")
	if err != nil {
		return false, fmt.Errorf("%w: read the cgroup of pid %d: %w", ErrIdentityMismatch, pid, err)
	}
	for _, line := range strings.Split(string(data), "\n") {
		if rel, ok := strings.CutPrefix(strings.TrimSpace(line), "0::/"); ok && c.rel != "" {
			return rel == c.rel || strings.HasPrefix(rel, c.rel+"/"), nil
		}
	}
	return false, fmt.Errorf("%w: no cgroup of pid %d to compare with %s", ErrIdentityMismatch, pid, c.unitName)
}

// searchScopeDirs returns every directory named unitName in the current user's
// user@<uid>.service subtree (resolved from <procRoot>/self/cgroup) and nowhere
// else. An error means the search was not complete, so finding nothing then
// says nothing about the unit.
func searchScopeDirs(cgroupRoot, procRoot, unitName string) ([]string, error) {
	if !isValidScopeUnit(unitName) {
		return nil, fmt.Errorf("%w: invalid scope unit %q", ErrIdentityMismatch, unitName)
	}
	userMgrRel, err := resolveUserManagerCgroupRel(procRoot, os.Getuid())
	if err != nil {
		return nil, err
	}
	searchRoot := filepath.Join(cgroupRoot, filepath.FromSlash(userMgrRel))
	info, statErr := os.Stat(searchRoot)
	if statErr != nil || !info.IsDir() {
		return nil, fmt.Errorf("%w: user manager cgroup %s not found", ErrIdentityMismatch, userMgrRel)
	}
	matches, err := collectScopeMatches(os.DirFS(searchRoot), unitName)
	for i := range matches {
		matches[i] = filepath.Join(searchRoot, filepath.FromSlash(matches[i]))
	}
	if err != nil {
		return matches, fmt.Errorf("%w: search %s: %w", ErrIdentityMismatch, userMgrRel, err)
	}
	return matches, nil
}

// collectScopeMatches walks tree for directories named unitName and reports an
// error when any part of it was not read.
func collectScopeMatches(tree fs.FS, unitName string) ([]string, error) {
	var matches []string
	var unread error
	walkErr := fs.WalkDir(tree, ".", func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			// A cgroup removed during the walk had no process and no child,
			// so it cannot have hidden the unit. A missing root is not that.
			if p == "." || !cgroupRemoved(err) {
				unread = err
			}
			return fs.SkipDir
		}
		if d.IsDir() && d.Name() == unitName {
			matches = append(matches, p)
			return fs.SkipDir
		}
		return nil
	})
	return matches, errors.Join(walkErr, unread)
}

// cgroupRemoved reports whether err says the cgroup no longer exists: ENOENT
// on open, or ENODEV on a file opened just before the removal. The kernel
// removes only a cgroup with no process in it.
func cgroupRemoved(err error) bool {
	return errors.Is(err, fs.ErrNotExist) || errors.Is(err, syscall.ENODEV)
}

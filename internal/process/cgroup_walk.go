//go:build unix

package process

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"syscall"
)

// maxScopeCgroups bounds the walk of the cgroups a vendor tree nests in its
// scope. A larger tree is unreadable, which fails closed.
const maxScopeCgroups = 4096

// readProcs lists the processes of the scope and of every cgroup nested in it:
// cgroup.procs names only the direct members.
func (c *cgroupScope) readProcs() ([]int, error) {
	var pids []int
	visited := 0
	err := filepath.WalkDir(c.dirPath, func(p string, d fs.DirEntry, err error) error {
		if err != nil {
			if cgroupRemoved(err) {
				return fs.SkipDir
			}
			return err
		}
		if !d.IsDir() {
			return nil
		}
		if visited++; visited > maxScopeCgroups {
			return fmt.Errorf("%w: more than %d cgroups", ErrIdentityMismatch, maxScopeCgroups)
		}
		own, err := c.directProcs(p)
		pids = append(pids, own...)
		return err
	})
	if err != nil {
		return nil, fmt.Errorf("list the processes of %s: %w", c.unitName, err)
	}
	return pids, nil
}

func (c *cgroupScope) directProcs(dir string) ([]int, error) {
	data, err := readRootFile(dir, "cgroup.procs")
	if err != nil {
		if cgroupRemoved(err) {
			return nil, nil
		}
		return nil, fmt.Errorf("read cgroup.procs: %w", err)
	}
	pids, ok := parseCgroupProcs(string(data))
	if !ok {
		return nil, fmt.Errorf("%w: malformed cgroup.procs in %s", ErrStartFailed, c.unitName)
	}
	return pids, nil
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

package database

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// exportTarget is where an export lands, resolved and checked. Every file
// operation on it goes through root, which refuses a name that leaves the
// directory, a symlink included.
type exportTarget struct {
	root *os.Root
	// dir is the directory the user chose, with its own symlinks resolved.
	dir  string
	base string
	// exists says a regular file is already there: replacing it needs the
	// caller's confirmation.
	exists bool
}

func badExportPath(why string) error {
	return errcode.New(errcode.DatabaseExportPathInvalid, "the export path is not allowed: "+why)
}

// close releases the directory handle.
func (t *exportTarget) close() {
	if err := t.root.Close(); err != nil {
		return
	}
}

// resolveExportPath checks an export path from the save dialog (database.mdx
// §6). The directory is the one the user chose, so its own symlinks are followed
// once, here; the file may not be a directory, a device or another special file,
// and a symlink is accepted only when it points inside that directory. The
// caller closes the target.
func resolveExportPath(path string) (*exportTarget, error) {
	dir, base, err := splitExportPath(path)
	if err != nil {
		return nil, err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, badExportPath("the directory cannot be opened")
	}
	t := &exportTarget{root: root, dir: dir, base: base}
	if t.exists, err = t.inspect(); err != nil {
		t.close()
		return nil, err
	}
	return t, nil
}

// splitExportPath validates the text of a path and returns its real directory
// and file name.
func splitExportPath(path string) (dir, base string, err error) {
	switch {
	case path == "" || len(path) > MaxPathBytes || strings.ContainsRune(path, 0):
		return "", "", badExportPath("the path is empty, too long or malformed")
	case !filepath.IsAbs(path) || filepath.Clean(path) != path:
		return "", "", badExportPath("the path must be absolute and clean")
	}
	dir, err = filepath.EvalSymlinks(filepath.Dir(path))
	if err != nil {
		return "", "", badExportPath("the directory does not exist")
	}
	if info, statErr := os.Stat(dir); statErr != nil || !info.IsDir() {
		return "", "", badExportPath("the parent is not a directory")
	}
	return dir, filepath.Base(path), nil
}

// inspect looks at the file the export will replace.
func (t *exportTarget) inspect() (bool, error) {
	info, err := t.root.Lstat(t.base)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, badExportPath("the file cannot be inspected")
	}
	if info.Mode()&fs.ModeSymlink != 0 {
		if info, err = t.followLink(); err != nil {
			return false, err
		}
	}
	if !info.Mode().IsRegular() {
		return false, badExportPath("the file is a directory, a device or another special file")
	}
	return true, nil
}

// followLink resolves a symlink at the destination; it must stay inside the
// directory.
func (t *exportTarget) followLink() (fs.FileInfo, error) {
	target, err := filepath.EvalSymlinks(filepath.Join(t.dir, t.base))
	if err != nil || !within(t.dir, target) {
		return nil, badExportPath("the file is a symlink pointing outside the directory")
	}
	info, err := os.Lstat(target)
	if err != nil {
		return nil, badExportPath("the file cannot be inspected")
	}
	return info, nil
}

// within reports whether target is strictly inside dir.
func within(dir, target string) bool {
	rel, err := filepath.Rel(dir, target)
	return err == nil && rel != "." && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && !filepath.IsAbs(rel)
}

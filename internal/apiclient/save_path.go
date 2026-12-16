package apiclient

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

const maxSavePathBytes = 4096

type saveTarget struct {
	root   *os.Root
	dir    string
	base   string
	exists bool
}

func badSavePath(why string) error {
	return errcode.New(errcode.APIClientSavePathInvalid, "the save path is not allowed: "+why)
}

func (t *saveTarget) close() {
	if t == nil || t.root == nil {
		return
	}
	if err := t.root.Close(); err != nil {
		return
	}
}

// resolveSaveTarget validates a file path returned by the main-process save
// dialog. It refuses non-absolute or unclean paths, directories, devices,
// FIFOs, sockets, and symlinks pointing outside the chosen directory.
func resolveSaveTarget(path string) (*saveTarget, error) {
	dir, base, err := splitSavePath(path)
	if err != nil {
		return nil, err
	}
	root, err := os.OpenRoot(dir)
	if err != nil {
		return nil, badSavePath("the directory cannot be opened")
	}
	t := &saveTarget{root: root, dir: dir, base: base}
	exists, err := t.inspect()
	if err != nil {
		t.close()
		return nil, err
	}
	t.exists = exists
	return t, nil
}

func splitSavePath(path string) (dir, base string, err error) {
	switch {
	case path == "" || len(path) > maxSavePathBytes || strings.ContainsRune(path, 0):
		return "", "", badSavePath("the path is empty, too long or malformed")
	case !filepath.IsAbs(path) || filepath.Clean(path) != path:
		return "", "", badSavePath("the path must be absolute and clean")
	}
	dir, err = filepath.EvalSymlinks(filepath.Dir(path))
	if err != nil {
		return "", "", badSavePath("the directory does not exist")
	}
	info, statErr := os.Stat(dir)
	if statErr != nil || !info.IsDir() {
		return "", "", badSavePath("the parent is not a directory")
	}
	return dir, filepath.Base(path), nil
}

func (t *saveTarget) inspect() (bool, error) {
	info, err := t.root.Lstat(t.base)
	if errors.Is(err, fs.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, badSavePath("the file cannot be inspected")
	}
	if info.Mode()&fs.ModeSymlink != 0 {
		info, err = t.followLink()
		if err != nil {
			return false, err
		}
	}
	if !info.Mode().IsRegular() {
		return false, badSavePath("the file is a directory, a device or another special file")
	}
	return true, nil
}

func (t *saveTarget) followLink() (fs.FileInfo, error) {
	target, err := filepath.EvalSymlinks(filepath.Join(t.dir, t.base))
	if err != nil || !withinDir(t.dir, target) {
		return nil, badSavePath("the file is a symlink pointing outside the directory")
	}
	info, err := os.Lstat(target)
	if err != nil {
		return nil, badSavePath("the file cannot be inspected")
	}
	return info, nil
}

func withinDir(dir, target string) bool {
	rel, err := filepath.Rel(dir, target)
	return err == nil && rel != "." && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && !filepath.IsAbs(rel)
}

func (t *saveTarget) createTemp(exchangeID string) (*os.File, string, error) {
	name := ".fugue-api-" + exchangeID + ".tmp"
	f, err := t.root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return nil, "", badSavePath("could not create temporary file")
	}
	return f, name, nil
}

func (t *saveTarget) commitTemp(tmpName string, overwrite bool) error {
	if overwrite {
		if err := t.root.Rename(tmpName, t.base); err != nil {
			return badSavePath("could not finalize saved response file")
		}
		return nil
	}
	if err := t.root.Link(tmpName, t.base); err != nil {
		if errors.Is(err, fs.ErrExist) {
			return badSavePath("the file already exists and overwrite was not confirmed")
		}
		return badSavePath("could not finalize saved response file")
	}
	t.removeTemp(tmpName)
	return nil
}

func (t *saveTarget) removeTemp(tmpName string) {
	if tmpName == "" {
		return
	}
	if err := t.root.Remove(tmpName); err != nil {
		return
	}
}

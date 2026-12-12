package sshconn

import (
	"errors"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"unicode"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Limits of the files the host reads on the renderer's say (SSH-11).
const (
	// MaxKeyFileBytes is the largest private key file.
	MaxKeyFileBytes = 64 * 1024
	// maxKnownHostsBytes bounds ~/.ssh/known_hosts.
	maxKnownHostsBytes = 4 * 1024 * 1024
)

// expandKeyPath resolves a stored key path: absolute, or starting with ~/ and
// then relative to home.
func expandKeyPath(path, home string) (string, error) {
	switch {
	case strings.HasPrefix(path, "~/"):
		if home == "" {
			return "", errcode.New(errcode.SSHKeyFileInvalid, "the key file path cannot be resolved")
		}
		return filepath.Join(home, path[2:]), nil
	case filepath.IsAbs(path):
		return filepath.Clean(path), nil
	default:
		return "", errcode.New(errcode.SSHKeyFileInvalid, "the key file path is not absolute")
	}
}

// openConfined opens a regular file of at most limit bytes. It opens with
// O_NONBLOCK so a FIFO planted at the path cannot block the host, and checks
// type and size on the open descriptor, not on the path, so nothing can be
// swapped in between. The caller closes the file.
func openConfined(path string, limit int64) (*os.File, os.FileInfo, error) {
	f, err := os.OpenFile(filepath.Clean(path), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil, nil, errcode.New(errcode.SSHKeyFileNotFound, "key file not found: "+safeBase(path))
		}
		return nil, nil, errcode.New(errcode.SSHKeyFileInvalid, "the key file cannot be opened")
	}
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		closeQuietly(f)
		return nil, nil, errcode.New(errcode.SSHKeyFileInvalid, "the key file is not a regular file")
	}
	if info.Size() > limit {
		closeQuietly(f)
		return nil, nil, errcode.New(errcode.SSHKeyFileInvalid, "the key file is too large")
	}
	return f, info, nil
}

// readConfined reads a file opened by openConfined into one buffer sized from
// the descriptor, so no copy of the bytes is left behind by a growing read. A
// file that grew past its size is refused. It returns the bytes and the file
// mode; the caller zeroes the bytes.
func readConfined(path string, limit int64) ([]byte, fs.FileMode, error) {
	f, info, err := openConfined(path, limit)
	if err != nil {
		return nil, 0, err
	}
	defer closeQuietly(f)
	buf := make([]byte, info.Size()+1)
	n, err := io.ReadFull(f, buf)
	switch {
	case err == nil:
		// The extra byte was filled: the file grew after the stat.
		clear(buf)
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file changed while it was read")
	case !errors.Is(err, io.ErrUnexpectedEOF) && !errors.Is(err, io.EOF):
		clear(buf)
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file cannot be read")
	}
	return buf[:n], info.Mode(), nil
}

// safeBase is the file name only, with control and bidi characters removed.
func safeBase(path string) string {
	return strings.Map(func(r rune) rune {
		if !unicode.IsPrint(r) {
			return -1
		}
		return r
	}, filepath.Base(path))
}

// widerThan0600 reports a mode that gives group or others any access.
func widerThan0600(mode fs.FileMode) bool { return mode.Perm()&0o077 != 0 }

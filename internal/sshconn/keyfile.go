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

// readConfined reads a regular file of at most limit bytes. It opens with
// O_NONBLOCK so a FIFO planted at the path cannot block the host, and checks
// type and size on the open descriptor, not on the path, so nothing can be
// swapped in between. It returns the bytes and the file mode. The caller zeroes
// the bytes.
func readConfined(path string, limit int64) ([]byte, fs.FileMode, error) {
	f, err := os.OpenFile(filepath.Clean(path), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil, 0, errcode.New(errcode.SSHKeyFileNotFound, "key file not found: "+safeBase(path))
		}
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file cannot be opened")
	}
	defer closeQuietly(f)
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() {
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file is not a regular file")
	}
	if info.Size() > limit {
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file is too large")
	}
	// One byte over the limit catches a file that grew after the stat.
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || int64(len(data)) > limit {
		clear(data)
		return nil, 0, errcode.New(errcode.SSHKeyFileInvalid, "the key file cannot be read")
	}
	return data, info.Mode(), nil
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

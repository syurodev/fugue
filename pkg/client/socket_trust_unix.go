//go:build linux || darwin

package client

import (
	"context"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"syscall"
)

func dialTrustedSocket(ctx context.Context, path string) (net.Conn, error) {
	if err := validateSocket(path); err != nil {
		return nil, err
	}
	return dialPeer(ctx, path, os.Getuid())
}

// dialPeer connects and hands the connection over only if the process behind
// it runs as uid.
func dialPeer(ctx context.Context, path string, uid int) (net.Conn, error) {
	conn, err := (&net.Dialer{}).DialContext(ctx, "unix", path)
	if err != nil {
		return nil, fmt.Errorf("connect socket: %w", err)
	}
	if err = validatePeer(conn, uid); err != nil {
		closeBestEffort(conn)
		return nil, err
	}
	return conn, nil
}

func validateSocket(path string) error {
	// The path checked must be the path dialled. Linux dials a relative one
	// starting with "@" as an abstract socket, and the kernel resolves ".."
	// after following a symlink, where filepath.Dir only drops it.
	if !filepath.IsAbs(path) || filepath.Clean(path) != path {
		return fmt.Errorf("socket path is not an absolute, clean path: %w", ErrUntrustedHost)
	}
	// Lstat: a symlinked directory is refused, as the hosts refuse it.
	dir, err := os.Lstat(filepath.Dir(path))
	if err != nil {
		return fmt.Errorf("stat socket directory: %w", err)
	}
	if err = trustPrivate(dir, true); err != nil {
		return err
	}
	info, err := os.Lstat(path)
	if err != nil {
		return fmt.Errorf("stat socket: %w", err)
	}
	st, ok := info.Sys().(*syscall.Stat_t)
	if !ok || int64(st.Uid) != int64(os.Getuid()) || info.Mode()&os.ModeSocket == 0 || info.Mode().Perm()&0o077 != 0 {
		return fmt.Errorf("socket ownership or permissions: %w", ErrUntrustedHost)
	}
	return nil
}

func validatePeer(conn net.Conn, uid int) error {
	sc, ok := conn.(syscall.Conn)
	if !ok {
		return ErrUntrustedHost
	}
	raw, err := sc.SyscallConn()
	if err != nil {
		return fmt.Errorf("socket credentials: %w", err)
	}
	var peerErr error
	if err = raw.Control(func(fd uintptr) { peerErr = checkPeer(fd, uid) }); err != nil || peerErr != nil {
		return fmt.Errorf("socket credentials: %w", ErrUntrustedHost)
	}
	return nil
}

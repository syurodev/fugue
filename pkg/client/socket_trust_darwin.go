//go:build darwin

package client

import (
	"math"

	"golang.org/x/sys/unix"
)

func checkPeer(fd uintptr, uid int) error {
	if fd > uintptr(math.MaxInt) {
		return ErrUntrustedHost
	}
	cred, err := unix.GetsockoptXucred(int(fd), unix.SOL_LOCAL, unix.LOCAL_PEERCRED)
	if err != nil || int64(cred.Uid) != int64(uid) {
		return ErrUntrustedHost
	}
	return nil
}

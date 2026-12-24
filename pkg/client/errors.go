package client

import (
	"errors"
	"strings"
)

// The typed failures a caller can branch on. They carry no detail beyond what
// the host already showed on the wire: no internal cause and no secret ever
// reaches this package's errors.
var (
	// ErrBackgroundDisabled reports that background mode is disabled.
	ErrBackgroundDisabled = errors.New("background mode disabled")
	// ErrBackgroundOwned reports another process owns the background lease.
	ErrBackgroundOwned = errors.New("background lease already owned")
	// ErrUntrustedHost means discovery or its peer failed an ownership or permissions check.
	ErrUntrustedHost = errors.New("untrusted host discovery or peer")
	// ErrHostNotRunning means no host is there: host.json is absent, or the
	// socket file is missing, or nothing accepts on it (ENOENT, ECONNREFUSED).
	// The caller may start a host or retry (auto-start is F10.2b).
	ErrHostNotRunning = errors.New("host is not running")
	// ErrHostUnavailable means the host was reached but hung up or reset the
	// connection during the probe (ECONNRESET, EPIPE, EOF). It may be draining,
	// restarting or overloaded: retry. It is NOT proof that no host is alive and
	// must never alone justify starting a host or removing a socket.
	ErrHostUnavailable = errors.New("host did not answer (it may be restarting); try again")
	// ErrResyncRequired means the subscription fell too far behind and the
	// host ended the stream (host-api §6). The caller must discard its state
	// for the topic and subscribe again from a fresh snapshot.
	ErrResyncRequired = errors.New("the event stream fell behind and needs a resync")
	// ErrStreamEnded means the stream ended cleanly: the host is draining or
	// ended the subscription. The caller may resubscribe with its cursor.
	ErrStreamEnded = errors.New("the event stream ended")
	// ErrStreamMalformed means the host sent a subscription message this
	// client cannot interpret: a contract violation of the topic's owner.
	ErrStreamMalformed = errors.New("the host sent a subscription message with no known kind")
	// ErrDisconnected means this Client's one connection is gone: the
	// transport will never dial again (one Client is one connection is one
	// lease), so the caller redials — a fresh DialTrusted, which says a new Hello.
	ErrDisconnected = errors.New("the leased connection is gone; dial again")
	// ErrDataDirNotAbsolute is the static cause behind a SYNX_FUGUE_DATA_DIR
	// override that is not an absolute path; it is wrapped, never
	// constructed, at the call site.
	ErrDataDirNotAbsolute = errors.New("the data directory override must be an absolute path")
)

// VersionMismatchError is the typed shape of the host's unsupported_version
// rejection (Q-26 B): Hello found no common API version. HostAPIVersions are
// the host's supported versions, ascending, most preferred last, so a caller
// can tell "host older" from "host newer" (cli §2.3). The comparison against
// the client's own requirement is the caller's: it is what the F10.2b version
// handling implements over cli §2.3.
type VersionMismatchError struct {
	HostAPIVersions []string
}

// Error implements error. The message names the versions, never a secret.
func (e *VersionMismatchError) Error() string {
	if len(e.HostAPIVersions) == 0 {
		return "no Host API version in common with the host"
	}
	return "no Host API version in common with the host, which supports " +
		strings.Join(e.HostAPIVersions, ", ")
}

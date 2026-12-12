package sshconn

import (
	"crypto/ed25519"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"

	"golang.org/x/crypto/ssh"
	"golang.org/x/crypto/ssh/knownhosts"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// maxTrustedHostKeys bounds the fingerprints a configuration trusts.
const maxTrustedHostKeys = 64

const fingerprintPrefix = "SHA256:"

// validFingerprint reports whether fp is an OpenSSH SHA256 fingerprint: the
// prefix and 43 unpadded base64 characters.
func validFingerprint(fp string) bool {
	rest, ok := strings.CutPrefix(fp, fingerprintPrefix)
	if !ok || len(rest) != 43 {
		return false
	}
	for _, r := range rest {
		switch {
		case r >= 'A' && r <= 'Z', r >= 'a' && r <= 'z', r >= '0' && r <= '9', r == '+', r == '/':
		default:
			return false
		}
	}
	return true
}

// hostKeyChecker decides whether a server's key is acceptable for one hop
// (SSH-04, ssh.mdx §5). It never writes anything.
type hostKeyChecker struct {
	known   ssh.HostKeyCallback // nil when there is no known_hosts file
	trusted []string
	step    func(Step, StepStatus) // reports a step transition; may be nil
	hop     Hop
	// mu guards err and reached: the callback runs on the library's key
	// exchange goroutine, the reader is the caller of the handshake.
	mu  sync.Mutex
	err *ConnectError // the verdict when the key was refused
	// reached is true once the server presented its key, so a later failure is
	// an authentication failure.
	reached bool
}

// newHostKeyChecker reads ~/.ssh/known_hosts fresh. A missing file means no
// known hosts; one that is not a regular file, is too large or does not parse
// fails the attempt, because silently ignoring it would downgrade the check.
func newHostKeyChecker(home string, trusted []string, hop Hop) (*hostKeyChecker, *ConnectError) {
	c := &hostKeyChecker{trusted: trusted, hop: hop}
	if home == "" {
		return c, nil
	}
	path := filepath.Join(home, ".ssh", "known_hosts")
	f, _, err := openConfined(path, maxKnownHostsBytes)
	switch {
	case errcode.CodeOf(err) == errcode.SSHKeyFileNotFound:
		return c, nil
	case err != nil:
		return nil, connectErr(StepHostKey, hop, errcode.SSHConnectFailed, "known_hosts cannot be read")
	}
	defer closeQuietly(f)
	known, err := parseKnownHosts(f, path)
	if err != nil {
		return nil, connectErr(StepHostKey, hop, errcode.SSHConnectFailed, "known_hosts cannot be parsed")
	}
	c.known = known
	return c, nil
}

// parseKnownHosts parses the vetted open file. knownhosts.New takes a path and
// opens it itself, so where /dev/fd exists it is given the descriptor's own
// entry, which cannot be swapped for a FIFO after the check; elsewhere it gets
// the path, which was vetted a moment ago.
func parseKnownHosts(f *os.File, path string) (ssh.HostKeyCallback, error) {
	target := path
	if _, err := os.Stat("/dev/fd"); err == nil {
		if _, serr := f.Seek(0, io.SeekStart); serr != nil {
			return nil, errcode.Wrap(errcode.Internal, "seek known_hosts", serr)
		}
		target = "/dev/fd/" + strconv.Itoa(int(f.Fd()))
	}
	cb, err := knownhosts.New(target)
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "parse known_hosts", err)
	}
	return cb, nil
}

// probeKey is a fixed key no real server has. Presenting it to known_hosts
// returns the keys on file for a host without any server being involved.
func probeKey() (ssh.PublicKey, error) {
	k, err := ssh.NewPublicKey(ed25519.PublicKey(make([]byte, ed25519.PublicKeySize)))
	if err != nil {
		return nil, errcode.Wrap(errcode.Internal, "build the known_hosts probe key", err)
	}
	return k, nil
}

// algorithms returns the host key algorithms to offer (SSH-15): the types on
// file in known_hosts when there are any and nothing was trusted in Fugue
// (the way OpenSSH avoids a false mismatch for a server with several keys),
// otherwise the x/crypto defaults. ssh-rsa (SHA-1) is left out unless
// allowSHA1.
func (c *hostKeyChecker) algorithms(addr string, allowSHA1 bool) []string {
	var algs []string
	if c.known != nil && len(c.trusted) == 0 {
		algs = knownAlgorithms(c.known, addr)
	}
	if len(algs) == 0 {
		algs = ssh.SupportedAlgorithms().HostKeys
	}
	out := make([]string, 0, len(algs)+1)
	for _, a := range algs {
		// Certificate host keys are not offered: known_hosts is matched on the
		// plain key, and a certificate must not be a way around a revoked or
		// changed one.
		if a != ssh.KeyAlgoRSA && !strings.HasSuffix(a, "-cert-v01@openssh.com") {
			out = append(out, a)
		}
	}
	if allowSHA1 {
		out = append(out, ssh.KeyAlgoRSA)
	}
	return out
}

func knownAlgorithms(cb ssh.HostKeyCallback, addr string) []string {
	probe, err := probeKey()
	if err != nil {
		return nil
	}
	var kerr *knownhosts.KeyError
	if !errors.As(cb(addr, fakeAddr{}, probe), &kerr) {
		return nil
	}
	var out []string
	for _, k := range kerr.Want {
		for _, a := range algorithmsOf(k.Key) {
			if !slices.Contains(out, a) {
				out = append(out, a)
			}
		}
	}
	return out
}

// algorithmsOf lists the signature algorithms for a key type, SHA-2 first for
// RSA.
func algorithmsOf(k ssh.PublicKey) []string {
	if k.Type() == ssh.KeyAlgoRSA {
		return []string{ssh.KeyAlgoRSASHA512, ssh.KeyAlgoRSASHA256}
	}
	return []string{k.Type()}
}

// fakeAddr is the remote address passed to known_hosts, which looks at the
// host name first and only uses the address as a fallback.
type fakeAddr struct{}

func (fakeAddr) Network() string { return "tcp" }
func (fakeAddr) String() string  { return "0.0.0.0:0" }

// callback is the ssh.HostKeyCallback. The verdict, when negative, is kept in
// c.err as a typed error: x/crypto wraps what a callback returns, and the
// caller needs the code and the fingerprints back.
func (c *hostKeyChecker) callback(addr string, remote net.Addr, key ssh.PublicKey) error {
	c.mu.Lock()
	c.reached = true
	c.mu.Unlock()
	if c.step != nil {
		c.step(StepHostKey, StepRunning)
	}
	if err := c.verify(addr, remote, key); err != nil {
		c.mu.Lock()
		c.err = err
		c.mu.Unlock()
		return err
	}
	if c.step != nil {
		c.step(StepHostKey, StepOK)
		c.step(StepAuth, StepRunning)
	}
	return nil
}

// result returns the verdict of the last handshake and whether the server got
// as far as presenting its key.
func (c *hostKeyChecker) result() (*ConnectError, bool) {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.err, c.reached
}

func (c *hostKeyChecker) reset() {
	c.mu.Lock()
	c.err, c.reached = nil, false
	c.mu.Unlock()
}

func (c *hostKeyChecker) verify(addr string, remote net.Addr, key ssh.PublicKey) *ConnectError {
	// The key that identifies the host is the one under a certificate.
	if cert, ok := key.(*ssh.Certificate); ok {
		key = cert.Key
	}
	fp := ssh.FingerprintSHA256(key)
	var khErr error
	if c.known != nil {
		khErr = c.known(addr, remote, key)
		if khErr == nil {
			return nil
		}
		var revoked *knownhosts.RevokedError
		if errors.As(khErr, &revoked) {
			// A revoked key is never trustable, not even by a Trust.
			e := connectErr(StepHostKey, c.hop, errcode.SSHHostKeyRevoked, "the server's host key is revoked in known_hosts")
			e.Fingerprint = fp
			return e
		}
	}
	if slices.Contains(c.trusted, fp) {
		return nil
	}
	var kerr *knownhosts.KeyError
	// A host with a key on file (known_hosts, or trusted in Fugue, which never
	// writes known_hosts) that now shows another key is a change, not a new
	// host.
	known := slices.Clone(c.trusted)
	if errors.As(khErr, &kerr) {
		for _, k := range kerr.Want {
			known = append(known, ssh.FingerprintSHA256(k.Key))
		}
	}
	slices.Sort(known)
	known = slices.Compact(known)
	if len(known) > 0 {
		e := connectErr(StepHostKey, c.hop, errcode.SSHHostKeyChanged, "the server's host key changed")
		e.Fingerprint, e.Known = fp, known
		e.err = errcode.New(errcode.SSHHostKeyChanged,
			"the server's host key changed: was "+strings.Join(known, ", ")+", now "+fp)
		return e
	}
	e := connectErr(StepHostKey, c.hop, errcode.SSHHostKeyUnknown, "the server's host key is unknown: "+fp)
	e.Fingerprint = fp
	return e
}

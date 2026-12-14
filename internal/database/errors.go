package database

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"io"
	"net"
	"strings"
	"syscall"
	"unicode"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// MaxServerMessageBytes is the longest server error text that leaves the host
// (database.mdx §3).
const MaxServerMessageBytes = 2 * 1024

// maxVersionBytes bounds the version string a server reports.
const maxVersionBytes = 256

// ConnectError is a failed connection attempt: the coded error a client sees
// and the server's own error text after cleaning. Error carries only the fixed
// text of the code, never the server's text, a host or a user.
type ConnectError struct {
	err *errcode.Error
	// ServerMessage is the text the server sent, with the password
	// replaced by a marker, control characters dropped and cut at 2 KiB. It is untrusted.
	ServerMessage string
	// TunnelCode is the code the SSH service gave when the tunnel could not be
	// opened (for example ssh.host_key_unknown); empty otherwise.
	TunnelCode string
}

// Error implements error.
func (e *ConnectError) Error() string { return e.err.Error() }

// Unwrap exposes the coded error to errors.As and errcode.CodeOf.
func (e *ConnectError) Unwrap() error { return e.err }

// connectMessage is the fixed text of a connection failure code.
func connectMessage(code errcode.Code) (string, bool) {
	messages := [...]struct {
		code errcode.Code
		text string
	}{
		{errcode.DatabaseAuthFailed, "the database server refused the user or the authentication method"},
		{errcode.DatabaseDBNotFound, "the database does not exist on the server"},
		{errcode.DatabaseTLSFailed, "the TLS handshake with the database server failed"},
		{errcode.DatabaseTimeout, "the database server did not answer in time"},
		{errcode.DatabaseTunnelFailed, "the SSH tunnel to the database could not be opened"},
		{errcode.DatabaseUnreachable, "the database server could not be reached"},
		{errcode.Canceled, "the connection attempt was canceled"},
	}
	for _, m := range messages {
		if m.code == code {
			return m.text, true
		}
	}
	return "", false
}

func newConnectError(code errcode.Code, server string, spec *Spec) *ConnectError {
	msg, ok := connectMessage(code)
	if !ok {
		code = errcode.DatabaseUnreachable
		msg, _ = connectMessage(code)
	}
	return &ConnectError{err: errcode.New(code, msg), ServerMessage: scrub(server, spec.Password)}
}

// passwordMarker replaces each copy of the password in server text. It names
// what it hides, so a reader never mistakes the gap for an empty value.
const passwordMarker = "\u2039password\u203a"

// scrub cleans text a server sent before it leaves the host: it drops control
// and bidi characters, replaces every occurrence of the password with a visible
// marker, and cuts the result at 2 KiB. The user name is not a secret and stays
// in the text. The hidden characters go from the text and from the password
// first, so a password split by one is still found. Masking runs before the
// cut, so the cut never shows part of the password.
func scrub(text string, password []byte) string {
	text = stripHidden(text)
	text = maskPassword(text, stripHidden(string(password)))
	if len(text) > MaxServerMessageBytes {
		text = text[:cutAt(text, MaxServerMessageBytes)]
	}
	return text
}

// stripHidden drops control, format (bidi) characters and invalid UTF-8.
func stripHidden(s string) string {
	return strings.Map(func(r rune) rune {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) || r == utf8.RuneError {
			return -1
		}
		return r
	}, s)
}

// maskPassword replaces every copy of password with one marker. Copies match
// regardless of case and may overlap; overlapping copies merge into one marker.
func maskPassword(text, password string) string {
	if password == "" {
		return text
	}
	var out strings.Builder
	last, spanEnd := 0, -1 // spanEnd is the end of the open merged span, -1 if none
	spanStart := 0
	for i := range text {
		end, ok := foldPrefix(text[i:], password)
		if !ok {
			continue
		}
		end += i
		switch {
		case spanEnd >= 0 && i < spanEnd:
			spanEnd = max(spanEnd, end)
		default:
			if spanEnd >= 0 {
				out.WriteString(text[last:spanStart])
				out.WriteString(passwordMarker)
				last = spanEnd
			}
			spanStart, spanEnd = i, end
		}
	}
	if spanEnd < 0 {
		return text
	}
	out.WriteString(text[last:spanStart])
	out.WriteString(passwordMarker)
	out.WriteString(text[spanEnd:])
	return out.String()
}

// foldPrefix reports whether text starts with pw under Unicode simple case
// folding, and the byte length of the matched text (folding can change it).
func foldPrefix(text, pw string) (int, bool) {
	n := 0
	for _, p := range pw {
		if n >= len(text) {
			return 0, false
		}
		r, size := utf8.DecodeRuneInString(text[n:])
		if !foldEqual(r, p) {
			return 0, false
		}
		n += size
	}
	return n, true
}

func foldEqual(a, b rune) bool {
	if a == b {
		return true
	}
	for f := unicode.SimpleFold(a); f != a; f = unicode.SimpleFold(f) {
		if f == b {
			return true
		}
	}
	return false
}

// cutAt returns the largest cut point at or below limit that is a rune start
// and does not fall inside a marker.
func cutAt(text string, limit int) int {
	cut := limit
	for cut > 0 && !utf8.RuneStart(text[cut]) {
		cut--
	}
	for from := 0; ; {
		i := strings.Index(text[from:], passwordMarker)
		if i < 0 || from+i >= cut {
			break
		}
		start := from + i
		if cut < start+len(passwordMarker) {
			cut = start
			break
		}
		from = start + len(passwordMarker)
	}
	return cut
}

// cleanVersion cleans a server version string.
func cleanVersion(v string) string {
	v = scrub(v, nil)
	if len(v) > maxVersionBytes {
		v = v[:maxVersionBytes]
		for len(v) > 0 && !utf8.ValidString(v) {
			v = v[:len(v)-1]
		}
	}
	return v
}

// classifyTransport maps a failure below the protocol to a code: our own coded
// dial errors, then deadlines, TLS, and connection failures. ok is false when
// err is none of those and the caller must look at the protocol error.
func classifyTransport(err error) (errcode.Code, bool) {
	if c, ok := codedTransport(err); ok {
		return c, true
	}
	if isTLSError(err) {
		return errcode.DatabaseTLSFailed, true
	}
	var netErr net.Error
	switch {
	case errors.Is(err, context.DeadlineExceeded), errors.As(err, &netErr) && netErr.Timeout():
		return errcode.DatabaseTimeout, true
	case errors.Is(err, context.Canceled):
		return errcode.Canceled, true
	case isConnFailure(err):
		return errcode.DatabaseUnreachable, true
	}
	return "", false
}

func isTLSError(err error) bool {
	var (
		verify  *tls.CertificateVerificationError
		unknown x509.UnknownAuthorityError
		host    x509.HostnameError
		invalid x509.CertificateInvalidError
		alert   tls.AlertError
		record  tls.RecordHeaderError
	)
	switch {
	case errors.As(err, &verify), errors.As(err, &unknown), errors.As(err, &host), errors.As(err, &invalid), errors.As(err, &alert), errors.As(err, &record):
		return true
	}
	// The drivers report a server without TLS in text only.
	text := err.Error()
	return strings.Contains(text, "server refused TLS") || strings.Contains(text, "does not support TLS") || strings.Contains(text, "tls: ")
}

func isConnFailure(err error) bool {
	var opErr *net.OpError
	var dnsErr *net.DNSError
	return errors.As(err, &opErr) || errors.As(err, &dnsErr) ||
		errors.Is(err, syscall.ECONNREFUSED) || errors.Is(err, syscall.ECONNRESET) ||
		errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) || errors.Is(err, net.ErrClosed)
}

// cleanName cleans a database name a server sent.
func cleanName(name string) string {
	return scrub(name, nil)
}

// codedTransport finds, anywhere in the chain of err, one of our own transport
// codes: a dial failure the service itself coded.
func codedTransport(err error) (errcode.Code, bool) {
	for ; err != nil; err = errors.Unwrap(err) {
		var coded *errcode.Error
		if !errors.As(err, &coded) {
			return "", false
		}
		c := coded.Code()
		if c == errcode.DatabaseTunnelFailed || c == errcode.DatabaseUnreachable || c == errcode.DatabaseTimeout || c == errcode.DatabaseTLSFailed {
			return c, true
		}
		err = coded
	}
	return "", false
}

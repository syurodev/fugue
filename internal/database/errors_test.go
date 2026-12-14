package database

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"errors"
	"fmt"
	"io"
	"net"
	"strings"
	"syscall"
	"testing"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/platform/errcode"
)

// Server error text is untrusted: the password is masked, control and bidi
// characters go, and the text is cut at 2 KiB. The user name stays.
func TestScrubMasksThePasswordDropsControlCharactersAndCapsTheText(t *testing.T) {
	t.Parallel()
	hidden := []byte("zq9-canary")
	m := passwordMarker
	cases := map[string]string{
		"authentication failed for user \"app_user\" with zq9-canary": "authentication failed for user \"app_user\" with " + m,
		"role app_user does not exist":                                "role app_user does not exist",
		"split zq9-\x00canary by a control char":                      "split " + m + " by a control char",
		"split zq9-\u202ecanary by bidi":                              "split " + m + " by bidi",
		"line one\nline two\r\x1b[31mred":                             "line oneline two[31mred",
		"zq9-canaryzq9-canary":                                        m + m,
	}
	for in, want := range cases {
		if got := scrub(in, hidden); got != want {
			t.Errorf("scrub(%q) = %q, want %q", in, got, want)
		}
	}
	long := strings.Repeat("é", MaxServerMessageBytes)
	got := scrub(long, nil)
	if len(got) > MaxServerMessageBytes || !strings.HasPrefix(long, got) {
		t.Errorf("the cut text is %d bytes", len(got))
	}
	if got := scrub(strings.Repeat("a", MaxServerMessageBytes+10), nil); len(got) != MaxServerMessageBytes {
		t.Errorf("cut at %d bytes", len(got))
	}
	if got := scrub("bad \xff utf8", nil); strings.Contains(got, "\xff") {
		t.Errorf("invalid UTF-8 survived: %q", got)
	}
	if got := cleanVersion(strings.Repeat("v", 400)); len(got) != maxVersionBytes {
		t.Errorf("version cut at %d", len(got))
	}
	if got := cleanVersion("8.0.40\x00-log"); got != "8.0.40-log" {
		t.Errorf("version = %q", got)
	}
	if got := cleanName("sh\u202eop\n"); got != testShop {
		t.Errorf("name = %q", got)
	}
}

func TestConnectErrorCarriesOnlyTheFixedTextAndScrubbedServerMessage(t *testing.T) {
	t.Parallel()
	spec := &Spec{User: testUser, Password: []byte(testPassword)}
	ce := newConnectError(errcode.DatabaseAuthFailed, "FATAL: password "+testPassword+" wrong for "+testUser, spec)
	if errcode.CodeOf(ce) != errcode.DatabaseAuthFailed {
		t.Fatalf("code = %q", errcode.CodeOf(ce))
	}
	if strings.Contains(ce.Error(), testUser) || strings.Contains(ce.Error(), "FATAL") {
		t.Errorf("the error holds the server's text: %v", ce)
	}
	if strings.Contains(ce.ServerMessage, testPassword) {
		t.Errorf("the server message leaks: %q", ce.ServerMessage)
	}
	// An unknown code falls back to unreachable.
	if got := errcode.CodeOf(newConnectError("database.mystery", "", spec)); got != errcode.DatabaseUnreachable {
		t.Errorf("unknown code mapped to %q", got)
	}
}

var (
	errBadChain         = errors.New("bad")
	errServerRefusedTLS = errors.New("server refused TLS connection")
	errServerNoTLS      = errors.New("TLS requested but server does not support TLS")
	errSyntax           = errors.New("syntax error")
)

type timeoutErr struct{}

func (timeoutErr) Error() string   { return "i/o timeout" }
func (timeoutErr) Timeout() bool   { return true }
func (timeoutErr) Temporary() bool { return true }

func TestClassifyTransport(t *testing.T) {
	t.Parallel()
	cases := []struct {
		name string
		err  error
		want errcode.Code
		ok   bool
	}{
		{"tunnel", errcode.New(errcode.DatabaseTunnelFailed, "x"), errcode.DatabaseTunnelFailed, true},
		{"coded unreachable", errcode.New(errcode.DatabaseUnreachable, "x"), errcode.DatabaseUnreachable, true},
		{"deadline", context.DeadlineExceeded, errcode.DatabaseTimeout, true},
		{"wrapped deadline", fmt.Errorf("connect: %w", context.DeadlineExceeded), errcode.DatabaseTimeout, true},
		{"net timeout", &net.OpError{Err: timeoutErr{}}, errcode.DatabaseTimeout, true},
		{"canceled", context.Canceled, errcode.Canceled, true},
		{"unknown authority", x509.UnknownAuthorityError{}, errcode.DatabaseTLSFailed, true},
		{"hostname", x509.HostnameError{Host: "x"}, errcode.DatabaseTLSFailed, true},
		{"verification", &tls.CertificateVerificationError{Err: errBadChain}, errcode.DatabaseTLSFailed, true},
		{"alert", tls.AlertError(42), errcode.DatabaseTLSFailed, true},
		{"server refused tls", errServerRefusedTLS, errcode.DatabaseTLSFailed, true},
		{"mysql no tls", errServerNoTLS, errcode.DatabaseTLSFailed, true},
		{"refused", &net.OpError{Op: "dial", Err: syscall.ECONNREFUSED}, errcode.DatabaseUnreachable, true},
		{"dns", &net.DNSError{Err: "no such host"}, errcode.DatabaseUnreachable, true},
		{"eof", io.EOF, errcode.DatabaseUnreachable, true},
		{"unexpected eof", fmt.Errorf("read: %w", io.ErrUnexpectedEOF), errcode.DatabaseUnreachable, true},
		{"closed", net.ErrClosed, errcode.DatabaseUnreachable, true},
		{"other", errSyntax, "", false},
	}
	for _, tc := range cases {
		got, ok := classifyTransport(tc.err)
		if got != tc.want || ok != tc.ok {
			t.Errorf("%s: classify = %q, %v; want %q, %v", tc.name, got, ok, tc.want, tc.ok)
		}
	}
}

// A server may not flood ListDatabases: at most 10,000 names of at most 256
// bytes, cleaned.
func TestNameListIsCapped(t *testing.T) {
	t.Parallel()
	var l nameList
	if !l.add(strings.Repeat("é", 300)) || len(l.names[0]) > MaxDatabaseNameBytes || !strings.HasPrefix(strings.Repeat("é", 300), l.names[0]) {
		t.Fatalf("long name = %d bytes", len(l.names[0]))
	}
	l = nameList{}
	for i := range MaxDatabaseNames {
		if !l.add("db" + strings.Repeat("x", i%3)) {
			t.Fatalf("refused name %d", i)
		}
	}
	if l.add("one too many") || len(l.names) != MaxDatabaseNames {
		t.Fatalf("%d names kept, the next was accepted", len(l.names))
	}
	var c nameList
	c.add("sh\u202eop\n")
	if c.names[0] != "shop" {
		t.Fatalf("uncleaned name %q", c.names[0])
	}
}

// A short password is still masked; a short user name is left alone and does
// not damage the message.
func TestScrubKeepsAShortUserAndMasksAShortPassword(t *testing.T) {
	t.Parallel()
	msg := "password authentication failed for user \"e\" (pw x)"
	if got := scrub(msg, []byte("x")); got != "password authentication failed for user \"e\" (pw "+passwordMarker+")" {
		t.Errorf("scrub = %q", got)
	}
	spec := &Spec{User: "e", Password: []byte(testPassword)}
	ce := newConnectError(errcode.DatabaseAuthFailed, "role e rejected "+testPassword, spec)
	if ce.ServerMessage != "role e rejected "+passwordMarker {
		t.Errorf("server message = %q", ce.ServerMessage)
	}
}

// A password that holds or overlaps the marker text is still masked.
func TestScrubMasksAPasswordThatHoldsTheMarker(t *testing.T) {
	t.Parallel()
	m := passwordMarker
	cases := []struct{ text, pw, want string }{
		{"login x" + m + "y failed", "x" + m + "y", "login " + m + " failed"},
		{"bad " + m + "42 here", "word\u203a42", "bad \u2039pass" + m + " here"},
		{"pw " + m + " end", "ssword\u203a", "pw " + m[:len("\u2039pa")] + m + " end"},
	}
	for _, c := range cases {
		if got := scrub(c.text, []byte(c.pw)); got != c.want {
			t.Errorf("scrub(%q, %q) = %q, want %q", c.text, c.pw, got, c.want)
		}
	}
}

// Overlapping copies merge into one marker, and a copy echoed in another case
// is masked.
func TestScrubMasksOverlappingAndRecasedCopies(t *testing.T) {
	t.Parallel()
	m := passwordMarker
	cases := []struct{ text, pw, want string }{
		{"ababa", "aba", m},
		{"x ababab y", "abab", "x " + m + " y"},
		{"column \"hunter2secret\" does not exist", "Hunter2SECRET", "column \"" + m + "\" does not exist"},
		{"go \u212a here", "k", "go " + m + " here"},
	}
	for _, c := range cases {
		if got := scrub(c.text, []byte(c.pw)); got != c.want {
			t.Errorf("scrub(%q, %q) = %q, want %q", c.text, c.pw, got, c.want)
		}
	}
}

// Hidden characters in the text and in the password go before the match.
func TestScrubMatchesAfterHiddenCharactersGoFromBoth(t *testing.T) {
	t.Parallel()
	if got := scrub("ab\x01\x02cd", []byte("ab\x01cd")); got != passwordMarker {
		t.Errorf("scrub = %q", got)
	}
}

// The cut comes after the mask: it never exposes password bytes, never leaves
// half a marker, and stays valid UTF-8.
func TestScrubCutNeverExposesThePasswordOrHalfAMarker(t *testing.T) {
	t.Parallel()
	pw := []byte("zq9-canary")
	for pad := MaxServerMessageBytes - 2*len(passwordMarker); pad <= MaxServerMessageBytes+2; pad++ {
		in := strings.Repeat("a", pad) + "zq9-canary" + "zq9-" + "\x00" + "canary" + strings.Repeat("é", 10)
		got := scrub(in, pw)
		if len(got) > MaxServerMessageBytes || !utf8.ValidString(got) {
			t.Fatalf("pad %d: %d bytes, valid=%v", pad, len(got), utf8.ValidString(got))
		}
		if strings.Contains(got, "zq9") || strings.Contains(got, "canary") {
			t.Fatalf("pad %d: password bytes in the cut text", pad)
		}
		rest := strings.ReplaceAll(got, passwordMarker, "")
		if strings.ContainsAny(rest, "\u2039\u203a") || strings.Contains(rest, "passw") {
			t.Fatalf("pad %d: half a marker at the end: %q", pad, got[len(got)-12:])
		}
	}
}

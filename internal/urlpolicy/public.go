package urlpolicy

import (
	"net/netip"
	"net/url"
	"strconv"
	"strings"
)

// An address that is opened or fetched on its own keeps only a public https destination: no credentials,
// backslashes, control or bidi characters, and no loopback, private, link-local, CGNAT, multicast or internal
// host. FUG-394 added the check for the link of a code-change row; FUG-395 moved it here so a link and an
// image in a message use the same one.

const (
	schemeHTTPS = "https"
	schemeHTTP  = "http"
)

// IsPublicHTTPSURL is true when raw is an https URL to a public host.
func IsPublicHTTPSURL(raw string) bool {
	if raw == "" || hasUnsafeURLChar(raw) || len(raw) < len("https://") || !strings.EqualFold(raw[:len("https://")], "https://") {
		return false
	}
	authority := raw[len("https://"):]
	if end := strings.IndexAny(authority, "/?#"); end >= 0 {
		authority = authority[:end]
	}
	if authority == "" || strings.ContainsAny(authority, `@\`) {
		return false
	}
	parsed, err := url.Parse(raw)
	if err != nil || parsed.Scheme != schemeHTTPS || parsed.User != nil {
		return false
	}
	return validPort(parsed.Port()) && !blockedHost(parsed.Hostname())
}

// validPort is true for no port or for digits only, 0 to 65535.
func validPort(port string) bool {
	if port == "" {
		return true
	}
	if len(port) > 5 || !onlyChars(port, "0123456789") {
		return false
	}
	number, err := strconv.Atoi(port)
	return err == nil && number <= 65535
}

// hasUnsafeURLChar finds whitespace, control characters and the bidi overrides and isolates.
func hasUnsafeURLChar(raw string) bool {
	for _, r := range raw {
		if r <= 0x20 || r >= 0x7f && r <= 0x9f || r >= 0x202a && r <= 0x202e || r >= 0x2066 && r <= 0x2069 {
			return true
		}
	}
	return false
}

func blockedHost(host string) bool {
	host = strings.ToLower(strings.TrimRight(host, "."))
	if host == "" || strings.ContainsFunc(host, func(r rune) bool { return r > 0x7f }) {
		// A non-ASCII host (full-width digits and dots, look-alike letters) can read as a private address
		// or an internal name once normalised; only its punycode (xn--) form passes.
		return true
	}
	if addr, err := netip.ParseAddr(host); err == nil {
		return blockedAddr(addr)
	}
	// A host whose last label is a number is an address in a form (decimal, hex, octal, short) this check
	// does not read, so it is refused rather than guessed.
	if numericLabel(host[strings.LastIndexByte(host, '.')+1:]) || !strings.Contains(host, ".") {
		return true
	}
	return host == "localhost" || host == "home.arpa" ||
		strings.HasSuffix(host, ".localhost") || strings.HasSuffix(host, ".local") ||
		strings.HasSuffix(host, ".internal") || strings.HasSuffix(host, ".home.arpa")
}

func numericLabel(label string) bool {
	if hex, ok := strings.CutPrefix(label, "0x"); ok {
		return onlyChars(hex, "0123456789abcdef")
	}
	return label != "" && onlyChars(label, "0123456789")
}

func onlyChars(text, allowed string) bool {
	for _, r := range text {
		if !strings.ContainsRune(allowed, r) {
			return false
		}
	}
	return true
}

func blockedAddr(addr netip.Addr) bool {
	if addr.Zone() != "" {
		return true
	}
	addr = addr.Unmap()
	if addr.Is4() {
		return blockedIPv4(addr)
	}
	if addr.IsMulticast() || addr.IsPrivate() || addr.IsLinkLocalUnicast() {
		return true
	}
	b := addr.As16()
	embedded, ok := embeddedIPv4(&b)
	return ok && blockedIPv4(embedded)
}

// embeddedIPv4 is the IPv4 address an IPv6 one carries as a transition address: ::/96 and ::ffff:0:0/96
// (:: and ::1 land here and are refused), the NAT64 prefix 64:ff9b::/96 and 6to4 2002::/16.
func embeddedIPv4(b *[16]byte) (netip.Addr, bool) {
	switch {
	case allZero(b[:10]) && b[10] == b[11] && (b[10] == 0 || b[10] == 0xff):
		return netip.AddrFrom4([4]byte(b[12:16])), true
	case b[0] == 0x00 && b[1] == 0x64 && b[2] == 0xff && b[3] == 0x9b && allZero(b[4:12]):
		return netip.AddrFrom4([4]byte(b[12:16])), true
	case b[0] == 0x20 && b[1] == 0x02:
		return netip.AddrFrom4([4]byte(b[2:6])), true
	}
	return netip.Addr{}, false
}

func allZero(bytes []byte) bool {
	for _, b := range bytes {
		if b != 0 {
			return false
		}
	}
	return true
}

// blockedIPv4 refuses the unspecified, private, loopback, CGNAT, link-local and multicast ranges.
func blockedIPv4(addr netip.Addr) bool {
	for _, cidr := range [...]string{
		"0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8", "169.254.0.0/16",
		"172.16.0.0/12", "192.168.0.0/16", "224.0.0.0/3",
	} {
		if netip.MustParsePrefix(cidr).Contains(addr) {
			return true
		}
	}
	return false
}

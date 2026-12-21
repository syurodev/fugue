package urlpolicy

import (
	"net/netip"
	"strconv"
	"strings"
	"testing"
)

// The cases of the desktop client's shared/remoteImage.test.ts (the SSRF filter of FUG-154), run against the host's check.
// The cases of the desktop client's shared/remoteImage.test.ts (the SSRF filter of FUG-154), one
// "url | allowed | reason" per line, run against the host's check.
const clientSSRFCases = `
https://example.com/a.png | true | public domain
https://example.com./a.png | true | public domain with trailing dot
https://1.1.1.1/x.png | true | public IPv4
https://[2606:4700::1]/x.png | true | public IPv6
https://[::ffff:1.1.1.1]/x.png | true | public IPv4-mapped IPv6
https://[64:ff9b::101:101]/x.png | true | public NAT64 64:ff9b::1.1.1.1
https://[2002:101:101::1]/x.png | true | public 6to4 2002:101:101::1
https://100.63.255.255/x.png | true | just below CGNAT 100.64.0.0/10
https://100.128.0.0/x.png | true | just above CGNAT 100.64.0.0/10
https://172.15.255.255/x.png | true | just below RFC1918 172.16.0.0/12
https://172.32.0.0/x.png | true | just above RFC1918 172.16.0.0/12
https://localhost/a.png | false | localhost
https://LOCALHOST/a.png | false | uppercase localhost
https://localhost./a.png | false | trailing-dot localhost
https://sub.localhost/a.png | false | subdomain of localhost
https://sub.LOCALHOST./a.png | false | uppercase trailing-dot subdomain localhost
https://printer.local/a.png | false | .local mDNS domain
https://printer.local./a.png | false | .local with trailing dot
https://metadata.google.internal/a.png | false | .internal domain
https://nas.home.arpa/a.png | false | .home.arpa domain
https://router/a.png | false | single-label hostname
https://router./a.png | false | single-label hostname with trailing dot
https://0.0.0.0/a.png | false | 0.0.0.0/8 zero host
https://0/a.png | false | 0.0.0.0/8 shorthand 0
https://0.10.20.30/a.png | false | 0.0.0.0/8 non-zero
https://10.0.0.1/a.png | false | 10.0.0.0/8
https://100.64.0.1/a.png | false | 100.64.0.0/10 start
https://100.127.255.254/a.png | false | 100.64.0.0/10 end
https://127.0.0.1/a.png | false | 127.0.0.0/8 dotted
https://2130706433/a.png | false | 127.0.0.0/8 decimal
https://0x7f.1/a.png | false | 127.0.0.0/8 hex
https://127.1/a.png | false | 127.0.0.0/8 shorthand
https://0177.0.0.1/a.png | false | 127.0.0.0/8 octal
https://169.254.169.254/a.png | false | 169.254.0.0/16 link-local
https://172.16.0.1/a.png | false | 172.16.0.0/12 start
https://172.31.255.254/a.png | false | 172.16.0.0/12 end
https://192.168.1.1/a.png | false | 192.168.0.0/16
https://224.0.0.1/a.png | false | 224.0.0.0/4 multicast
https://239.255.255.250/a.png | false | 224.0.0.0/4 upper multicast
https://255.255.255.255/a.png | false | 255.255.255.255 broadcast
https://[::]/a.png | false | IPv6 unspecified ::
https://[::1]/a.png | false | IPv6 loopback ::1
https://[0:0:0:0:0:0:0:1]/a.png | false | IPv6 loopback expanded
https://[fc00::1]/a.png | false | IPv6 unique local fc00::/7
https://[fd12:3456:789a::1]/a.png | false | IPv6 unique local fd00::/8
https://[fe80::1]/a.png | false | IPv6 link-local fe80::/10
https://[febf:ffff::1]/a.png | false | IPv6 link-local upper febf::
https://[ff02::1]/a.png | false | IPv6 multicast ff00::/8
https://[::ffff:127.0.0.1]/a.png | false | IPv4-mapped loopback dotted
https://[::ffff:7f00:1]/a.png | false | IPv4-mapped loopback hex
https://[::ffff:192.168.1.1]/a.png | false | IPv4-mapped private 192.168.1.1
https://[::ffff:10.0.0.1]/a.png | false | IPv4-mapped private 10.0.0.1
https://[::ffff:169.254.169.254]/a.png | false | IPv4-mapped link-local 169.254.169.254
https://[::ffff:100.64.0.1]/a.png | false | IPv4-mapped CGNAT 100.64.0.1
https://[::ffff:224.0.0.1]/a.png | false | IPv4-mapped multicast 224.0.0.1
https://[64:ff9b::c0a8:101]/a.png | false | NAT64 private 192.168.1.1
https://[::7f00:1]/a.png | false | IPv4-compatible loopback ::7f00:1
https://[2002:c0a8:101::1]/a.png | false | 6to4 private 192.168.1.1
http://example.com/a.png | false | http scheme
data:image/png;base64,AAAA | false | data URL
file:///tmp/a.png | false | file URL
https://user@example.com/a.png | false | URL with user@
not a url | false | invalid URL
 | false | empty string
`

func TestIsPublicHTTPSURLPortsTheClientSSRFCases(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(clientSSRFCases), "\n") {
		parts := strings.Split(line, " | ")
		if got := IsPublicHTTPSURL(parts[0]); got != wantTrue(parts[1]) {
			t.Errorf("IsPublicHTTPSURL(%q) = %v, want %s (%s)", parts[0], got, parts[1], parts[2])
		}
	}
}

// credential stands for a password in the URLs below; it is not one.
const credential = "secret"

// "url | allowed": the port is digits only, 0 to 65535.
const portCases = `
https://example.com:443/x | true
https://example.com:65535/x | true
https://example.com:0/x | true
https://example.com:/x | true
https://example.com:65536/x | false
https://example.com:99999/x | false
https://example.com:123456/x | false
https://example.com:12a/x | false
https://example.com:-1/x | false
`

func TestIsPublicHTTPSURLChecksThePort(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(portCases), "\n") {
		parts := strings.Split(line, " | ")
		if got := IsPublicHTTPSURL(parts[0]); got != wantTrue(parts[1]) {
			t.Errorf("IsPublicHTTPSURL(%q) = %v, want %s", parts[0], got, parts[1])
		}
	}
}

func TestIsPublicHTTPSURLRefusesCredentials(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{
		"https://user:" + credential + "@example.com/a.png",
		"https://:" + credential + "@example.com/a.png",
	} {
		if IsPublicHTTPSURL(raw) {
			t.Errorf("IsPublicHTTPSURL(%q) = true, want false", raw)
		}
	}
}

func TestIsPublicHTTPSURL(t *testing.T) {
	t.Parallel()
	tests := map[string]bool{
		"https://github.com/acme/widgets/pull/42":          true,
		"HTTPS://Example.com/a?b=http://localhost":         true,
		"https://[2606:4700::1111]/x":                      true,
		"":                                                 false,
		"http://github.com/x":                              false,
		"https://":                                         false,
		"https://user@github.com/x":                        false,
		"https://github.com\\@evil.example/":               false,
		"https://github.com/a b":                           false,
		"https://github.com/\u202ex":                       false,
		"https://localhost/x":                              false,
		"https://router/x":                                 false,
		"https://box.local/x":                              false,
		"https://svc.internal/x":                           false,
		"https://127.0.0.1/x":                              false,
		"https://10.1.2.3/x":                               false,
		"https://172.20.0.1/x":                             false,
		"https://192.168.0.5/x":                            false,
		"https://169.254.169.254/x":                        false,
		"https://100.64.0.1/x":                             false,
		"https://2130706433/x":                             false,
		"https://0x7f.1/x":                                 false,
		"https://[::1]/x":                                  false,
		"https://[::ffff:127.0.0.1]/x":                     false,
		"https://[fe80::1]/x":                              false,
		"https://[fd00::1]/x":                              false,
		"https://[2002:7f00:1::]/x":                        false,
		"https://[64:ff9b::a00:1]/x":                       false,
		"https://\uff11\uff12\uff17.\uff10.\uff10.\uff11/": false,
		"https://foo.\uff4c\uff4f\uff43\uff41\uff4c/":      false,
		"https://router.\uff49\uff4e\uff54\uff45\uff52\uff4e\uff41\uff4c/x": false,
		"https://xn--bcher-kva.example/x":                                   true,
	}
	for raw, want := range tests {
		t.Run(raw, func(t *testing.T) {
			t.Parallel()
			if got := IsPublicHTTPSURL(raw); got != want {
				t.Fatalf("IsPublicHTTPSURL(%q) = %v, want %v", raw, got, want)
			}
		})
	}
}

// wantTrue reads the "true" of a case table.
func wantTrue(text string) bool { return text == strconv.FormatBool(true) }

func TestIsBlockedAddressReservedRanges(t *testing.T) {
	t.Parallel()
	blocked := []string{
		"198.18.0.1", "198.19.255.254", "192.0.0.8", "192.0.2.7", "198.51.100.9", "203.0.113.200", "192.88.99.1",
		"2001::1", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "2001:db8::1", "fec0::1", "100::1", "64:ff9b:1::1", "64:ff9b:1:ffff::1",
		"::ffff:198.18.0.1", "64:ff9b::c000:201",
	}
	for _, text := range blocked {
		if !IsBlockedAddress(netip.MustParseAddr(text)) {
			t.Errorf("IsBlockedAddress(%s) = false, want true", text)
		}
	}
	for _, text := range []string{"8.8.8.8", "198.17.255.255", "198.20.0.0", "192.0.3.1", "93.184.216.34", "2606:2800:220:1::1", "2001:4860:4860::8888", "100:0:0:1::1"} {
		if IsBlockedAddress(netip.MustParseAddr(text)) {
			t.Errorf("IsBlockedAddress(%s) = true, want false", text)
		}
	}
	for _, raw := range []string{"https://198.18.0.1/a.png", "https://203.0.113.5/a.png", "https://[2001:db8::1]/a.png"} {
		if IsPublicHTTPSURL(raw) {
			t.Errorf("IsPublicHTTPSURL(%q) = true, want false", raw)
		}
	}
}

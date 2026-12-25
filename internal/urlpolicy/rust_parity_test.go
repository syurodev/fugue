package urlpolicy

import (
	"bytes"
	"encoding/json"
	"flag"
	"net/netip"
	"net/url"
	"os"
	"slices"
	"strings"
	"testing"
	"unicode/utf8"
)

// rustParityFile is read by the Rust port (core/crates/urlpolicy). Every expected value in it is
// what this package does.
const rustParityFile = "../../core/crates/urlpolicy/testdata/parity.json"

var _ = flag.Bool("update", false, "rewrite the vectors the Rust port reads")

type rustURLVector struct {
	In string `json:"in"`
	// IsPublicHTTPSURL.
	Public bool `json:"public,omitempty"`
	// ClassifyLink as "kind openable public", omitted when blocked.
	Link string `json:"link,omitempty"`
	// ClassifyImageSrc as "kind allowed", omitted when blocked.
	Image string `json:"image,omitempty"`
	Path  string `json:"path,omitempty"`
	// ClassifyBadge.
	Badge string `json:"badge,omitempty"`
	Label string `json:"label,omitempty"`
	// The lower-cased url.Parse hostname, the wording of a remote image load.
	Host string `json:"host,omitempty"`
}

type rustAddressVector struct {
	In      string `json:"in"`
	Parses  bool   `json:"parses,omitempty"`
	Blocked bool   `json:"blocked,omitempty"`
}

func rustURLCase(in string) rustURLVector {
	v := rustURLVector{In: in, Public: IsPublicHTTPSURL(in)}
	if link := ClassifyLink(in); link.Kind != KindBlocked {
		v.Link = string(link.Kind) + flagText(" open", link.Openable) + flagText(" public", link.PublicHTTPS)
	}
	image := ClassifyImageSrc(in)
	if image.Kind != KindBlocked {
		v.Image = string(image.Kind) + flagText(" allowed", image.Allowed)
		v.Path = image.LocalPath
	}
	if badge, ok := ClassifyBadge(in); ok {
		v.Badge, v.Label = string(badge.Kind), badge.Label
	}
	if parsed, err := url.Parse(in); err == nil {
		if host := strings.ToLower(parsed.Hostname()); utf8.ValidString(host) && isASCII(host) {
			v.Host = host
		}
	}
	return v
}

func flagText(word string, on bool) string {
	if on {
		return word
	}
	return ""
}

func isASCII(text string) bool {
	for i := range len(text) {
		if text[i] >= utf8.RuneSelf {
			return false
		}
	}
	return true
}

// words splits a list written one entry per space.
func words(list string) []string { return strings.Split(list, " ") }

func rustHosts() []string {
	return words("example.com EXAMPLE.com example.com. example.com.. .example.com a.b.co localhost LOCALHOST localhost. " +
		"a.localhost a.local a.internal home.arpa a.home.arpa arpa local.example xn--bcher-kva.example router " +
		"1.1.1.1 1.1.1.1. 01.1.1.1 1.1.1 1.1 1 2130706433 017700000001 0x7f000001 0x7f.1 0x7f.0.0.1 127.1 127.0.0.01 " +
		"a.0x a.0xg a.0x1f a.123 a.1a 999.999.999.999 256.1.1.1 127.0.0.1 127.0.0.1. 0.0.0.0 10.0.0.1 172.16.0.1 172.32.0.1 " +
		"192.168.1.1 169.254.169.254 100.64.0.1 100.128.0.1 198.18.0.1 192.0.0.1 224.0.0.1 255.255.255.255 8.8.8.8 " +
		"[::1] [::] [::1%25eth0] [fe80::1%25a] [2606:4700::1] [2606:4700::1%25] [::ffff:127.0.0.1] [::ffff:1.1.1.1] [::127.0.0.1] " +
		"[::1.1.1.1] [64:ff9b::7f00:1] [64:ff9b::101:101] [64:ff9b:1::1] [2002:7f00:1::] [2002:101:101::1] [fd00::1] [fc00::1] " +
		"[fe80::1] [fec0::1] [ff02::1] [100::1] [2001::1] [2001:db8::1] [2001:4860:4860::8888] [0:0:0:0:0:0:0:1] [::ffff:0:1.1.1.1] " +
		"[1.1.1.1] [example.com] [::1 ::1] ::1 [::ffff:01.1.1.1] [00000::1] [1::2::3] [] [%3A%3A1] [%253A%253A1] " +
		"%31%32%37.0.0.1 127%2E0%2E0%2E1 local%68ost example%2Ecom example%2ecom %65xample.com exa%00mple.com ex%25ample.com " +
		"127.0.0.1%25x a%253A.com a.com%25 %ff.com %c3%a9.com é.com еxample.com example。com １２７.0.0.1 " +
		"\u212a.example.com \u0130.example.com local\u017f.com a%20b.com a+b.com a,b.com a;b.com a=b.com a&b.com a$b.com a!b.com " +
		"a*b.com a'b.com a(b).com a<b>.com a\"b.com a_b.com a~b.com a{b}.com a|b.com a^b.com a`b.com a\\b.com a%.com a%2.com a%zz.com " +
		"github.com www.github.com GitHub.com linear.app acme.atlassian.net -a.atlassian.net a-b.atlassian.net atlassian.net")
}

func rustPaths() []string {
	return words(" / /x /a/b /a/b/ /%zz /%41 /a%2Fb /a%20b /%E2%80%AE /%E2%80%8B /%00 /%ff /caf%C3%A9 /o/r /o/r/pull/1 " +
		"/o/r/issues/2 /o/r/commit/abcdef1 /issue/FUG-1 /w/issue/fug-2/title /browse/AB-3 /x?y=1#z /x#%zz /x?%zz /x#a#b " +
		"/this-is-a-very-long-final-path-segment-name /a:b //a /\\evil")
}

func rustPorts() []string {
	return words(" : :0 :1 :443 :8443 :65535 :65536 :99999 :123456 :00443 :-1 :1a :1:2 ::")
}

func rustUsers() []string {
	return words(" @ user@ user:pass@ :@ a%40b@ a@b@ %zz@ a\\b@ a/@ a?@ a#@ é@ a!$&'()*+,;=@")
}

func rustSchemes() []string {
	return words("https:// http:// HTTPS:// Https:// https:/ https: //  ftp:// file:// wss:// h%74tps:// 1https:// ")
}

// rustSpecial holds the whole inputs no combination of parts makes.
func rustSpecial() []string {
	return []string{
		"", " ", "*", "?", "#", ":", "a:", "a/b:c", "%", "%zz", "https://", "https:///x", "https:////x", "https:x", "https://?x", "https://#x",
		" https://example.com/a ", "\thttps://example.com/a\n", "https://exa mple.com/", "https://example.com/\u00a0x", "https://example.com/\x01",
		"https://example.com/\x7f", "https://example.com/\u0085x", "https://example.com/\u2066x", "https://example.com/\u200bx",
		"https://example.com/#\x01", "https://example.com\\@evil.com", "https://example.com/?a=\\b", "https://[::1]x", "https://[::1", "https://::1]",
		"https://a[::1]", "https://[::1]]", "https://[::1]:80:80", "https://example.com:80]", "http://a:b:c/", "ftp://a:b:80/", "ftp://a:80:b/",
		"mailto:", "mailto:a@b.c", "MAILTO:a@b.c", "mAiLtO:a@b.c", "ma\u0130lto:a@b.c", "mailto:a@b.c?", "mailto:a@b.c?attach", "mailto:a@b.c?ATTACH=x",
		"mailto:a@b.c?x=1;attachment=y", "mailto:a@b.c?+attach+=y", "mailto:a@b.c?%20attach=y", "mailto:a@b.c?%zz=1&attach=2", "mailto:a@b.c?#attach=1",
		"mailto:a@b.c#?attach=1", "mailto:a@b.c?&&", "mailto:a@b.c?att%61chment=1", "mailto:a@b.c?=attach",
		"file:", "file:x", "file:/x", "file://", "file:///", "file:////a", "file://LOCALHOST/a", "file://local\u017fost/a", "file://%6cocalhost/a",
		"file://localhost:/a", "file://u@localhost/a", "file:///a%2F..%2Fb", "file:///a%00b", "file:///a%ffb", "file:///a?b#c", "File:///C:/x",
		"a.png", "a b.png", "./a:b.png", "a:b.png", "1:b", "~/x", "C:\\x.png", "\\\\host\\x", "//host/x", "/a/%zz", "é.png",
		"data:,x", "javascript:x", "java\tscript:x", "vbscript:x", "about:blank", "h-t+p.s:x", "-a:b",
		"https://u:p@github.com/o/r", "https://github.com/o/r/pull/1\u202e", "https://github.com/o//r", "https://github.com/ o / r ",
		"https://github.com/o./r-_/pull/007", "https://github.com/ö/r", "https://github.com/o/r/pull/1/files/x", "https://github.com/o/r/commit/123456",
	}
}

func rustInputs() []string {
	var out []string
	add := func(in ...string) { out = append(out, in...) }
	add(rustSpecial()...)
	for _, host := range rustHosts() {
		add("https://"+host+"/p", "http://"+host+"/o/r/pull/1", "https://"+host+":8443/p", "file://"+host+"/p")
	}
	for _, path := range rustPaths() {
		for _, host := range words("example.com github.com linear.app acme.atlassian.net 127.0.0.1") {
			add("https://" + host + path)
		}
		add("file://"+path, "http://localhost"+path)
	}
	for _, port := range rustPorts() {
		for _, host := range words("example.com [2606:4700::1] 10.0.0.1 github.com") {
			add("https://"+host+port+"/x", "ftp://"+host+port)
		}
	}
	for _, user := range rustUsers() {
		for _, host := range words("example.com [2606:4700::1] 127.0.0.1") {
			add("https://"+user+host+"/x", "file://"+user+host+"/x")
		}
	}
	for _, scheme := range rustSchemes() {
		for _, host := range words("example.com 127.0.0.1 localhost [::1]") {
			add(scheme+host, scheme+host+"/a?b#c")
		}
	}
	add(rustByteInputs()...)
	add(rustTableInputs()...)
	slices.Sort(out)
	return slices.Compact(out)
}

// rustByteInputs holds every ASCII byte, and each escape of one, at the places that decide where a host
// ends.
func rustByteInputs() []string {
	out := make([]string, 0, 8*128)
	for b := range 128 {
		c := string(rune(b))
		escaped := "%" + string("0123456789ABCDEF"[b>>4]) + string("0123456789abcdef"[b&15])
		out = append(out, "https://exa"+c+"mple.com/x", "https://example.com"+c, c+"https://example.com/x", "https://example.com/x"+c+"y",
			"https://exa"+escaped+"mple.com/x", "https://[::1%25"+escaped+"]/", "file:///a"+escaped, "mailto:a@b.c?"+escaped+"attach=1")
	}
	return out
}

// rustTableInputs holds the lines of the case tables of this package's own tests.
func rustTableInputs() []string {
	var out []string
	replacer := strings.NewReplacer("<tab>", "\t", "<empty>", "", "<spaces>", "   ", "\\u0430", "\u0430")
	for _, table := range []string{badgeCases, noBadgeCases, misleadingHosts, imageSrcCases, localPathCases, linkCases, clientSSRFCases, portCases} {
		for _, line := range strings.Split(strings.TrimSpace(table), "\n") {
			first, _, _ := strings.Cut(line, " | ")
			first, _, _ = strings.Cut(first, " => ")
			out = append(out, replacer.Replace(first))
		}
	}
	return out
}

func rustAddresses() []string {
	out := words("x 1.2.3 1.2.3.4.5 01.2.3.4 1.2.3.04 256.1.1.1 1..2.3 :: ::1 1::2::3 12345:: ::ffff:01.2.3.4 fe80::1% fe80::1%eth0 " +
		"1.2.3.4%x %x ::%x [::1] 1:2:3:4:5:6:7:8 1:2:3:4:5:6:7:8:9 1:2:3:4:5:6:1.2.3.4 ::1.2.3.4 1.2.3.4:: 0:0:0:0:0:0:0:0 " +
		"2001:4860:4860::8888 ::FFFF:8.8.8.8 ::ffff:0:8.8.8.8 ::8.8.8.8 64:ff9b::8.8.8.8 64:ff9b::1:8.8.8.8 2002:808:808::1 2002:a00:1::")
	prefixes := append(blockedIPv4Prefixes(), blockedIPv6Prefixes()...)
	prefixes = append(prefixes, netip.MustParsePrefix("64:ff9b::/96"), netip.MustParsePrefix("2002::/16"), netip.MustParsePrefix("::ffff:0:0/96"))
	for _, prefix := range prefixes {
		first := prefix.Masked().Addr()
		last := lastAddress(prefix)
		for _, addr := range []netip.Addr{first.Prev(), first, last, last.Next()} {
			if !addr.IsValid() {
				continue
			}
			out = append(out, addr.String())
			if addr.Is4() {
				out = append(out, "::ffff:"+addr.String(), "::"+addr.String(), "64:ff9b::"+addr.String())
				b := addr.As4()
				out = append(out, netip.AddrFrom16([16]byte{0x20, 0x02, b[0], b[1], b[2], b[3], 15: 1}).String())
			}
		}
	}
	slices.Sort(out)
	return slices.Compact(out)
}

func lastAddress(prefix netip.Prefix) netip.Addr {
	bytes := prefix.Masked().Addr().AsSlice()
	for i := prefix.Bits(); i < len(bytes)*8; i++ {
		bytes[i/8] |= 0x80 >> (i % 8)
	}
	addr, _ := netip.AddrFromSlice(bytes)
	return addr
}

func generateRustParity(t *testing.T) []byte {
	t.Helper()
	var out bytes.Buffer
	line := func(v any) {
		encoded, err := json.Marshal(v)
		if err != nil {
			t.Fatal(err)
		}
		out.Write(encoded)
	}
	out.WriteString("{\"urls\":[\n")
	for i, in := range rustInputs() {
		if i > 0 {
			out.WriteString(",\n")
		}
		line(rustURLCase(in))
	}
	out.WriteString("\n],\"addresses\":[\n")
	for i, in := range rustAddresses() {
		if i > 0 {
			out.WriteString(",\n")
		}
		v := rustAddressVector{In: in}
		if addr, err := netip.ParseAddr(in); err == nil {
			v.Parses, v.Blocked = true, IsBlockedAddress(addr)
		}
		line(v)
	}
	out.WriteString("\n]}\n")
	return out.Bytes()
}

// Regenerate with -update; the Go core is frozen, so a difference here means the vectors were
// edited.
func TestURLPolicyVectorsForTheRustPortAreCurrent(t *testing.T) {
	t.Parallel()
	got := generateRustParity(t)
	if f := flag.Lookup("update"); f != nil && f.Value.String() == "true" {
		if err := os.WriteFile(rustParityFile, got, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(rustParityFile)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Fatal("stale vectors, run `go tool task test-pkg PKG='./internal/urlpolicy/ -update' RUN=RustPort`")
	}
}

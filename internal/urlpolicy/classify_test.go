package urlpolicy

import (
	"strings"
	"testing"
)

// The cases of the desktop client's classifyImageSrc table (shared/remoteImage.test.ts), one
// "src | kind | allowed" per line; a tab in a src is written as <tab> as <tab>, and an empty one as <empty>.
const imageSrcCases = `
./a.png | local | false
../a.png | local | false
a.png | local | false
/tmp/a.png | local | false
~/a.png | local | false
file:///tmp/a.png | local | false
FILE:///tmp/a.png | local | false
https://example.com/a.png | remote | true
HTTPS://example.com/a.png | remote | true
https://192.168.1.1/a.png | remote | false
https://[::1]/a.png | remote | false
http://example.com/a.png | blocked | false
data:image/png;base64,AAAA | blocked | false
javascript:alert(1) | blocked | false
vbscript:msgbox(1) | blocked | false
ftp://example.com/a.png | blocked | false
blob:app://app/1 | blocked | false
//example.com/a.png | blocked | false
https:// | blocked | false
<empty> | blocked | false
<spaces> | blocked | false
java<tab>script:alert(1) | blocked | false
`

func TestClassifyImageSrc(t *testing.T) {
	t.Parallel()
	replacer := strings.NewReplacer("<tab>", "\t", "<empty>", "", "<spaces>", "   ")
	for _, line := range strings.Split(strings.TrimSpace(imageSrcCases), "\n") {
		parts := strings.Split(line, " | ")
		raw, kind, allowed := replacer.Replace(parts[0]), Kind(parts[1]), wantTrue(parts[2])
		if kind == "remote" {
			kind = KindRemote
		}
		got := ClassifyImageSrc(raw)
		if got.Kind != kind || got.Allowed != allowed {
			t.Errorf("ClassifyImageSrc(%q) = %+v, want kind %s allowed %v", raw, got, kind, allowed)
		}
	}
}

func TestClassifyImageSrcLocalPath(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(localPathCases), "\n") {
		raw, want, _ := strings.Cut(line, " => ")
		if want == "<none>" {
			want = ""
		}
		got := ClassifyImageSrc(raw)
		if got.Kind != KindLocal || got.LocalPath != want || got.Allowed {
			t.Errorf("ClassifyImageSrc(%q) = %+v, want a local image at %q", raw, got, want)
		}
	}
}

// "src => path"; <none> is a file: URL that is not read.
const localPathCases = `
./a.png => ./a.png
~/pics/a.png => ~/pics/a.png
file:///tmp/a%20b.png => /tmp/a b.png
file://localhost/tmp/a => /tmp/a
FILE:///tmp/a.png => /tmp/a.png
file://evil.example/a => <none>
file://localhost:8080/tmp/a => <none>
file:///tmp/%zz => <none>
`

// "target | kind | openable | public https".
const linkCases = `
https://example.com/a | web | true | true
HTTPS://Example.com | web | true | true
http://example.com/a | web | true | false
https://localhost:3000/a | web | true | false
https://192.168.1.1/ | web | true | false
mailto:dev@example.test | mail | true | false
MAILTO:dev@example.test | mail | true | false
mailto:dev@example.test?subject=Hi&body=x | mail | true | false
mailto:dev@example.test?attach=/etc/passwd | mail | false | false
mailto:dev@example.test?subject=x&Attachment=/etc/passwd | mail | false | false
mailto:dev@example.test?%41ttach=/etc/passwd | mail | false | false
mailto:dev@example.test?body=attach | mail | true | false
https://user@example.com/a | web | true | false
https://example.com/a b | web | false | false
javascript:alert(1) | blocked | false | false
data:text/html,x | blocked | false | false
file:///etc/passwd | blocked | false | false
ftp://example.com/x | blocked | false | false
/relative/path | blocked | false | false
`

func TestClassifyLink(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(linkCases), "\n") {
		parts := strings.Split(line, " | ")
		got := ClassifyLink(parts[0])
		if string(got.Kind) != parts[1] || got.Openable != wantTrue(parts[2]) || got.PublicHTTPS != wantTrue(parts[3]) {
			t.Errorf("ClassifyLink(%q) = %+v, want %v", parts[0], got, parts[1:])
		}
	}
	for _, raw := range []string{"", "  ", "https://example.com/\u202ex", "https://exa\tmple.com/"} {
		if got := ClassifyLink(raw); got.Openable || got.PublicHTTPS {
			t.Errorf("ClassifyLink(%q) = %+v, want it refused", raw, got)
		}
	}
}

package urlpolicy

import (
	"net/url"
	"strings"
)

// Kind is what an address in a message is.
type Kind string

// The kinds of a link or an image source.
const (
	// KindWeb is an http or https address; KindMail a mailto address. Both leave the app when opened.
	KindWeb  Kind = "web"
	KindMail Kind = "mail"
	// KindLocal is a path on this machine (relative, absolute, "~/" or a file: URL); only an image source
	// has it, and it is read through the host, never fetched.
	KindLocal Kind = "local"
	// KindBlocked is any other scheme (javascript:, data:, ftp:, blob:, ...) or an unusable address.
	KindBlocked Kind = "blocked"
	// KindRemote is the https address of an image.
	KindRemote Kind = "remote"
)

// Link is the verdict on the target of a link.
type Link struct {
	Kind Kind
	// Openable is true when a click may hand the address to the system browser or mail client: http, https
	// or mailto, with no whitespace, control or bidi character in it.
	Openable bool
	// PublicHTTPS is true when the address is an https URL to a public host (IsPublicHTTPSURL): the only
	// kind the host treats as safe to act on without a click.
	PublicHTTPS bool
}

// ClassifyLink says what a click on the link target raw may do.
func ClassifyLink(raw string) Link {
	trimmed := strings.TrimSpace(raw)
	lower := strings.ToLower(trimmed)
	var out Link
	switch {
	case strings.HasPrefix(lower, "https://"), strings.HasPrefix(lower, "http://"):
		out.Kind = KindWeb
	case strings.HasPrefix(lower, "mailto:"):
		out.Kind = KindMail
	default:
		out.Kind = KindBlocked
		return out
	}
	out.Openable = !hasUnsafeURLChar(trimmed) && (out.Kind != KindMail || !mailAttaches(trimmed))
	out.PublicHTTPS = IsPublicHTTPSURL(trimmed)
	return out
}

// mailAttaches is true when a mailto: address asks the mail client to attach a file: an "attach" or
// "attachment" parameter, in any case.
func mailAttaches(raw string) bool {
	_, query, ok := strings.Cut(raw, "?")
	if !ok {
		return false
	}
	query, _, _ = strings.Cut(query, "#")
	for _, pair := range strings.FieldsFunc(query, func(r rune) bool { return r == '&' || r == ';' }) {
		name, _, _ := strings.Cut(pair, "=")
		if decoded, err := url.QueryUnescape(name); err == nil {
			name = decoded
		}
		if name = strings.ToLower(strings.TrimSpace(name)); name == "attach" || name == "attachment" {
			return true
		}
	}
	return false
}

// Image is the verdict on the source of a markdown image.
type Image struct {
	// Kind is KindRemote (a valid https URL), KindLocal or KindBlocked.
	Kind Kind
	// Allowed is true only for a remote image on a public host (IsPublicHTTPSURL): the one kind a client
	// may fetch. A remote image that is not allowed is shown as its alt text; a local one is never "allowed"
	// here, it is read through the host's ReadLocalImage, which has its own policy.
	Allowed bool
	// LocalPath is the path to ask the host for when Kind is KindLocal and a path could be read.
	LocalPath string
}

// ClassifyImageSrc classifies a markdown image source: https is remote, a path or a file: URL is local, and
// everything else (http:, data:, javascript:, a protocol-relative "//host", a control character) is blocked.
func ClassifyImageSrc(raw string) Image {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" || hasControl(trimmed) || strings.HasPrefix(trimmed, "//") {
		return Image{Kind: KindBlocked}
	}
	if scheme, ok := schemeOf(trimmed); ok {
		switch scheme {
		case schemeHTTPS:
			if parsed, err := url.Parse(trimmed); err != nil || parsed.Scheme != schemeHTTPS || parsed.Hostname() == "" {
				return Image{Kind: KindBlocked}
			}
			return Image{Kind: KindRemote, Allowed: IsPublicHTTPSURL(trimmed)}
		case "file":
			path, ok := localFilePath(trimmed)
			if !ok {
				return Image{Kind: KindLocal}
			}
			return Image{Kind: KindLocal, LocalPath: path}
		default:
			return Image{Kind: KindBlocked}
		}
	}
	return Image{Kind: KindLocal, LocalPath: trimmed}
}

// hasControl finds a control character; unlike hasUnsafeURLChar it allows the space.
func hasControl(value string) bool {
	for _, r := range value {
		if r < 0x20 || r == 0x7f {
			return true
		}
	}
	return false
}

// schemeOf reads a leading "scheme:" (a letter, then letters, digits, "+", "-" or ".").
func schemeOf(value string) (string, bool) {
	for i, r := range value {
		switch {
		case r == ':' && i > 0:
			return strings.ToLower(value[:i]), true
		case isLetter(r), i > 0 && (isDigit(r) || strings.ContainsRune("+-.", r)):
		default:
			return "", false
		}
	}
	return "", false
}

// localFilePath reads the path of a file: URL. A host part other than empty or "localhost" is refused.
func localFilePath(raw string) (string, bool) {
	parsed, err := url.Parse(raw)
	if err != nil || parsed.Path == "" {
		return "", false
	}
	if host := parsed.Hostname(); parsed.Port() != "" || host != "" && !strings.EqualFold(host, "localhost") {
		return "", false
	}
	return parsed.Path, true
}

func isLetter(r rune) bool { return r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' }

func isDigit(r rune) bool { return r >= '0' && r <= '9' }

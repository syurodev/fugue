package transcript

import (
	"net/url"
	"strings"
	"unicode/utf8"

	"github.com/syurodev/fugue/internal/urlpolicy"
)

// The wording a client shows in place of an image it cannot draw (GPUI T.G5, FUG-549). The host writes it so
// the client writes no words; the shape follows the reference client's line "[image: alt · …/short/path]".

const (
	// imageFallbackTooltip is the tooltip on the fallback line.
	imageFallbackTooltip = "This image could not be shown"
	// noImageAlt stands in for an image with no description.
	noImageAlt = "no description"
	// maxImageAlt bounds the description carried into the label, in bytes.
	maxImageAlt = 120
	// maxShortPath bounds the tail of a path in the label, in characters.
	maxShortPath = 48
)

// imageFallbackLabel is the line a client shows for an image it cannot draw. Only a local image names its
// path, because a remote address is not shown to the reader in the line.
func imageFallbackLabel(alt, kind, path string) string {
	label := cleanAlt(alt)
	if label == "" {
		label = noImageAlt
	}
	if kind == string(urlpolicy.KindLocal) && path != "" {
		label += " · " + shortPath(path)
	}
	return strings.ToValidUTF8("[image: "+label+"]", "")
}

// imageLoadWording is the host's wording for the click that loads a remote image: the label names the host
// only, never the whole address, and the tooltip says what loading tells that host. Both are empty for an
// image that is not remote and allowed, which a client never fetches.
func imageLoadWording(class *urlpolicy.Image, src string) (label, tooltip string) {
	if class.Kind != urlpolicy.KindRemote || !class.Allowed {
		return "", ""
	}
	parsed, err := url.Parse(src)
	if err != nil || parsed.Hostname() == "" {
		return "", ""
	}
	host := strings.ToValidUTF8(strings.ToLower(parsed.Hostname()), "")
	return "Load image from " + host, "This image is fetched from " + host + " through Fugue; that site learns your IP address and when you looked."
}

// cleanAlt trims the description, folds line breaks and control characters to spaces and cuts it at a
// character boundary.
func cleanAlt(alt string) string {
	alt = strings.Map(func(r rune) rune {
		switch {
		case r < 0x20 || r == 0x7f:
			return ' '
		case urlpolicy.IsInvisibleRune(r):
			return -1
		}
		return r
	}, alt)
	alt = strings.Join(strings.Fields(alt), " ")
	if len(alt) <= maxImageAlt {
		return alt
	}
	cut := maxImageAlt
	for cut > 0 && !utf8.RuneStart(alt[cut]) {
		cut--
	}
	return strings.TrimSpace(alt[:cut]) + "…"
}

// shortPath is a short form of a path: its last two segments, cut at 48 characters, with a leading ellipsis
// when segments were dropped or the path is absolute.
func shortPath(path string) string {
	parts := strings.FieldsFunc(path, func(r rune) bool { return r == '/' || r == '\\' })
	kept := parts[:0:0]
	for _, part := range parts {
		if part != "." {
			kept = append(kept, part)
		}
	}
	tail := strings.Join(kept[max(len(kept)-2, 0):], "/")
	if runes := []rune(tail); len(runes) > maxShortPath {
		tail = string(runes[:maxShortPath-1]) + "…"
	}
	if len(kept) > 2 || strings.HasPrefix(path, "/") {
		return "…/" + tail
	}
	return tail
}

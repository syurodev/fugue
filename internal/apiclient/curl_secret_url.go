package apiclient

import (
	"regexp"
	"strconv"
	"strings"

	"github.com/syurodev/fugue/internal/secrets"
)

// extractEncodedURLSecrets finds secrets that are written percent-encoded in
// the path or the fragment of the URL (FUG-443). The query is already split
// out and decoded by splitCurlURL, so extractQuery covers it.
//
// Rule: each path segment (split at "/") and each fragment token (split at
// "/", "?", "&", "=", "#"), taken between templates, is percent-decoded ONCE
// (lenientUnescape, no "+" handling). When the decoded text contains a secret,
// the whole raw token is replaced with a {{url_secret}} reference. That fails
// closed: a token that only partly decodes to a secret is replaced entirely.
// The decode is lenient: a valid "%XX" is decoded, anything else (a stray "%",
// "%zz") is left as written, so one bad escape does not hide a secret next to
// it. The raw form was already searched by the caller. Double encoding ("%2541") is decoded once, so
// "%41" is what the search sees. Nothing is decoded and re-encoded: the rest of
// the URL stays byte-identical. Text inside a valid "{{name}}" template is never
// decoded or replaced, and a token that decodes to "{{x}}" is not a template.
func (e *curlSecretExtractor) extractEncodedURLSecrets(raw string) string {
	if !strings.Contains(raw, "%") {
		return raw
	}
	start := urlPathStart(raw)
	pathEnd := len(raw)
	if i := strings.IndexByte(raw[start:], '#'); i >= 0 {
		pathEnd = start + i
	}
	var b strings.Builder
	b.WriteString(raw[:start])
	b.WriteString(e.replaceEncodedTokens(raw[start:pathEnd], "/"))
	if pathEnd < len(raw) {
		b.WriteByte('#')
		b.WriteString(e.replaceEncodedTokens(raw[pathEnd+1:], "/?&=#"))
	}
	return b.String()
}

func (e *curlSecretExtractor) replaceEncodedTokens(s, delims string) string {
	var b strings.Builder
	last := 0
	for i := 0; i <= len(s); i++ {
		if i < len(s) && !strings.ContainsRune(delims, rune(s[i])) {
			continue
		}
		b.WriteString(e.replaceEncodedToken(s[last:i]))
		if i < len(s) {
			b.WriteByte(s[i])
		}
		last = i + 1
	}
	return b.String()
}

func (e *curlSecretExtractor) replaceEncodedToken(tok string) string {
	if !strings.Contains(tok, "%") {
		return tok
	}
	var b strings.Builder
	cursor := 0
	piece := func(from, to int) {
		p := tok[from:to]
		if dec := lenientUnescape(p); dec != p && len(secrets.Find(dec)) > 0 {
			b.WriteString(e.allocVar("url_secret", p, "url"))
			return
		}
		b.WriteString(p)
	}
	for _, m := range varRefValidRe.FindAllStringIndex(tok, -1) {
		piece(cursor, m[0])
		b.WriteString(tok[m[0]:m[1]])
		cursor = m[1]
	}
	piece(cursor, len(tok))
	return b.String()
}

// lenientUnescape decodes every valid "%XX" and leaves any other "%" as is.
// It never re-encodes anything; it is only used to search for secrets.
func lenientUnescape(s string) string {
	if !strings.Contains(s, "%") {
		return s
	}
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] == '%' && i+2 < len(s) {
			if v, err := strconv.ParseUint(s[i+1:i+3], 16, 8); err == nil && isHex(s[i+1]) && isHex(s[i+2]) {
				b.WriteByte(byte(v))
				i += 2
				continue
			}
		}
		b.WriteByte(s[i])
	}
	return b.String()
}

func isHex(c byte) bool {
	return c >= '0' && c <= '9' || c >= 'a' && c <= 'f' || c >= 'A' && c <= 'F'
}

// decodedSecretFound reports whether the lenient once-decoded form of v, when
// it differs from v, holds a secret shape.
func decodedSecretFound(v string) bool {
	dec := lenientUnescape(v)
	return dec != v && len(secrets.Find(dec)) > 0
}

var urlSchemeColonRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:`)

// urlPathStart is the index where the authority ends. "//" opens an authority
// only at the very start or right after "scheme:"; a "//" later on ("/a//b",
// "{{base}}/a//b") is part of the path. The authority ends at the first "/",
// "?" or "#" (an IPv6 zone such as "[fe80::1%25en0]" would not survive a
// comparison with u.Host). Without an authority the path starts at the first
// "/", "?" or "#".
func urlPathStart(raw string) int {
	base := 0
	if strings.HasPrefix(raw, "//") {
		base = 2
	} else if m := urlSchemeColonRe.FindStringIndex(raw); m != nil && strings.HasPrefix(raw[m[1]:], "//") {
		base = m[1] + 2
	}
	if end := strings.IndexAny(raw[base:], "/?#"); end >= 0 {
		return base + end
	}
	return len(raw)
}

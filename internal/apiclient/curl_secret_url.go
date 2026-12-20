package apiclient

import (
	"net/url"
	"strings"

	"github.com/syurodev/fugue/internal/secrets"
)

// extractEncodedURLSecrets finds secrets that are written percent-encoded in
// the path or the fragment of the URL (FUG-443). The query is already split
// out and decoded by splitCurlURL, so extractQuery covers it.
//
// Rule: each path segment (split at "/") and each fragment token (split at
// "/", "?", "&", "=", "#"), taken between templates, is percent-decoded ONCE
// (url.PathUnescape, no "+" handling). When the decoded text contains a secret,
// the whole raw token is replaced with a {{url_secret}} reference. That fails
// closed: a token that only partly decodes to a secret is replaced entirely.
// An invalid "%" escape means the token is searched in its raw form only
// (already done by the caller); double encoding ("%2541") is decoded once, so
// "%41" is what the search sees. Nothing is decoded and re-encoded: the rest of
// the URL stays byte-identical. Text inside a "{{...}}" template is never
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

// urlPathStart is the index where the authority ends, as in rawURLPath.
func urlPathStart(raw string) int {
	base := 0
	if i := strings.Index(raw, "//"); i >= 0 {
		base = i + 2
	}
	if end := strings.IndexAny(raw[base:], "/?#"); end >= 0 {
		return base + end
	}
	return len(raw)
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
		if dec, err := url.PathUnescape(p); err == nil && dec != p && len(secrets.Find(dec)) > 0 {
			b.WriteString(e.allocVar("url_secret", p, "url"))
			return
		}
		b.WriteString(p)
	}
	for _, m := range varRefSpanRe.FindAllStringIndex(tok, -1) {
		piece(cursor, m[0])
		b.WriteString(tok[m[0]:m[1]])
		cursor = m[1]
	}
	piece(cursor, len(tok))
	return b.String()
}

package apiclient

import (
	"net/url"
	"regexp"
	"strings"
	"unicode"
	"unicode/utf8"
)

var urlSchemeWithSlashRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:[/\\]`)

func isURLSlash(c byte) bool {
	return c == '/' || c == '\\'
}

// neutralizeValidTemplates replaces every valid {{var}} reference (matching
// varRefValidRe) with repl and strips control/format characters, returning
// the normalized string and the [start, end] byte span in s for each byte of norm.
func neutralizeValidTemplates(s, repl string) (norm string, spans [][2]int) {
	matches := varRefValidRe.FindAllStringIndex(s, -1)
	var b strings.Builder
	b.Grow(len(s))
	spans = make([][2]int, 0, len(s))
	pos := 0
	for _, m := range matches {
		appendLiteralStripped(&b, &spans, s, pos, m[0])
		for k := range len(repl) {
			b.WriteByte(repl[k])
			spans = append(spans, [2]int{m[0], m[1]})
		}
		pos = m[1]
	}
	appendLiteralStripped(&b, &spans, s, pos, len(s))
	return b.String(), spans
}

func appendLiteralStripped(b *strings.Builder, spans *[][2]int, s string, from, to int) {
	for i := from; i < to; {
		r, size := utf8.DecodeRuneInString(s[i:to])
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			i += size
			continue
		}
		for k := range size {
			b.WriteByte(s[i+k])
			*spans = append(*spans, [2]int{i, i + size})
		}
		i += size
	}
}

func hasSchemeWithSlash(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	for _, repl := range []string{"a", "", "/"} {
		norm, _ := neutralizeValidTemplates(trimmed, repl)
		if urlSchemeWithSlashRe.MatchString(norm) {
			return true
		}
		if repl == "" && len(norm) >= 2 && norm[0] == ':' && isURLSlash(norm[1]) && hasLeadingValidTemplate(trimmed) {
			return true
		}
	}
	return false
}

func hasLeadingValidTemplate(s string) bool {
	cleaned := strings.TrimLeftFunc(strings.TrimSpace(s), func(r rune) bool {
		return unicode.IsControl(r) || unicode.Is(unicode.Cf, r)
	})
	loc := varRefValidRe.FindStringIndex(cleaned)
	return loc != nil && loc[0] == 0
}

func hasLeadingDoubleSlash(raw string) bool {
	norm, _ := neutralizeValidTemplates(strings.TrimSpace(raw), "")
	return len(norm) >= 2 && isURLSlash(norm[0]) && isURLSlash(norm[1])
}

func hasMalformedScheme(raw string) bool {
	base, _, _ := strings.Cut(strings.TrimSpace(raw), "?")
	base, _, _ = strings.Cut(base, "#")
	idx := strings.Index(base, "://")
	if idx < 0 || strings.ContainsAny(base[:idx], `/\`) {
		return false
	}
	return !hasSchemeWithSlash(raw) && !hasLeadingTemplateSlashSlash(raw)
}

func hasLeadingTemplateSlashSlash(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, spans := neutralizeValidTemplates(trimmed, "a")
	_, ok := leadingTemplateAuthorityStart(norm, spans)
	return ok
}

func leadingTemplateAuthorityStart(norm string, spans [][2]int) (int, bool) {
	i := 0
	for i < len(norm) && spans[i][1]-spans[i][0] > 1 {
		i++
	}
	if i == 0 || i+1 >= len(norm) {
		return 0, false
	}
	if isURLSlash(norm[i]) && isURLSlash(norm[i+1]) {
		return skipUpToTwoSlashes(norm, i), true
	}
	return 0, false
}

func skipUpToTwoSlashes(norm string, start int) int {
	i := start
	for i < len(norm) && i-start < 2 && isURLSlash(norm[i]) {
		i++
	}
	return i
}

func firstSegmentHasAt(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, _ := neutralizeValidTemplates(trimmed, "a")
	return firstNormSegmentHasAt(norm)
}

func firstNormSegmentHasAt(norm string) bool {
	if norm == "" || strings.ContainsRune(`/?#\`, rune(norm[0])) {
		return false
	}
	seg := norm
	if idx := strings.IndexAny(norm, `/?#\`); idx >= 0 {
		seg = norm[:idx]
	}
	return strings.ContainsRune(seg, '@')
}

func splitNormAuthorityStart(orig, norm string, spans [][2]int) (int, bool) {
	if urlSchemeWithSlashRe.MatchString(norm) {
		colon := strings.IndexByte(norm, ':')
		return skipUpToTwoSlashes(norm, colon+1), true
	}
	if len(norm) >= 2 && norm[0] == ':' && isURLSlash(norm[1]) && hasLeadingValidTemplate(orig) {
		return skipUpToTwoSlashes(norm, 1), true
	}
	if len(norm) >= 2 && isURLSlash(norm[0]) && isURLSlash(norm[1]) {
		return skipUpToTwoSlashes(norm, 0), true
	}
	if start, ok := leadingTemplateAuthorityStart(norm, spans); ok {
		return start, true
	}
	if firstNormSegmentHasAt(norm) {
		return 0, true
	}
	return 0, false
}

// extractURLUserinfo inspects the URL authority across three valid-template
// expansions ("a", "", "/") and also runs url.Parse on each normalized form.
// Note: curl reads http:\\u:pw@h as user "http" and password "\\u:pw"; both
// interpretations are caught so neither form can leak credentials.
func extractURLUserinfo(raw string) (stripped, user, pass string, hasUser bool) {
	trimmed := strings.TrimSpace(raw)
	for _, repl := range []string{"a", "", "/"} {
		norm, spans := neutralizeValidTemplates(trimmed, repl)
		if authStart, ok := splitNormAuthorityStart(trimmed, norm, spans); ok {
			if stripped, user, pass, hasUser = extractNormAuthorityUserinfo(trimmed, norm, spans, authStart); hasUser {
				return stripped, user, pass, true
			}
		}
		// Belt-and-suspenders check via stdlib url.Parse; our text detector is
		// strictly a superset for RFC 3986 scheme/slash userinfo.
		if u, err := url.Parse(norm); err == nil && u.User != nil {
			user = u.User.Username()
			pass, _ = u.User.Password()
			u.User = nil
			return u.String(), user, pass, true
		}
	}
	return trimmed, "", "", false
}

func extractNormAuthorityUserinfo(orig, norm string, spans [][2]int, authStart int) (stripped, user, pass string, hasUser bool) {
	rest := norm[authStart:]
	authority := rest
	if authEnd := strings.IndexAny(rest, `/?#\`); authEnd >= 0 {
		authority = rest[:authEnd]
	}
	at := strings.LastIndexByte(authority, '@')
	if at < 0 {
		return "", "", "", false
	}
	origStart := len(orig)
	if authStart < len(spans) {
		origStart = spans[authStart][0]
	}
	origAt := spans[authStart+at][0]
	origAfterAt := spans[authStart+at][1]
	rawUser, pass, _ := strings.Cut(orig[origStart:origAt], ":")
	user = rawUser
	if dec, err := url.PathUnescape(rawUser); err == nil && isValidBasicUsername(dec) {
		user = dec
	}
	return orig[:origStart] + orig[origAfterAt:], user, pass, true
}

func isValidBasicUsername(s string) bool {
	if strings.ContainsRune(s, ':') {
		return false
	}
	for _, r := range s {
		if unicode.IsControl(r) || unicode.Is(unicode.Cf, r) {
			return false
		}
	}
	return true
}

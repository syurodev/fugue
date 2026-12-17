package apiclient

import (
	"net/url"
	"regexp"
	"strings"
	"unicode"
)

var urlSchemeWithSlashRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:[/\\]`)

// neutralizeTemplates replaces every balanced {{...}} span (with no nested braces)
// with a single neutral byte 'a' and returns the byte [start, end] span in s
// for each byte of norm.
func neutralizeTemplates(s string) (norm string, spans [][2]int) {
	var b strings.Builder
	b.Grow(len(s))
	spans = make([][2]int, 0, len(s))
	for i := 0; i < len(s); {
		if i+1 < len(s) && s[i] == '{' && s[i+1] == '{' {
			if end, ok := findBalancedTemplateEnd(s, i); ok {
				b.WriteByte('a')
				spans = append(spans, [2]int{i, end})
				i = end
				continue
			}
		}
		b.WriteByte(s[i])
		spans = append(spans, [2]int{i, i + 1})
		i++
	}
	return b.String(), spans
}

func findBalancedTemplateEnd(s string, start int) (int, bool) {
	for j := start + 2; j+1 < len(s); j++ {
		if s[j] == '{' {
			return 0, false
		}
		if s[j] == '}' && s[j+1] == '}' {
			return j + 2, true
		}
	}
	return 0, false
}

func hasSchemeWithSlash(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, _ := neutralizeTemplates(trimmed)
	return urlSchemeWithSlashRe.MatchString(norm)
}

func hasLeadingTemplateSlashSlash(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, spans := neutralizeTemplates(trimmed)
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
	if (norm[i] == '/' && norm[i+1] == '/') || (norm[i] == '\\' && norm[i+1] == '\\') {
		return skipAuthoritySlashes(norm, i), true
	}
	return 0, false
}

func skipAuthoritySlashes(norm string, start int) int {
	i := start
	for i < len(norm) && (norm[i] == '/' || norm[i] == '\\') {
		i++
	}
	return i
}

func firstSegmentHasAt(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, _ := neutralizeTemplates(trimmed)
	if norm == "" || strings.ContainsRune(`/?#\`, rune(norm[0])) {
		return false
	}
	seg := norm
	if idx := strings.IndexAny(norm, `/?#\`); idx >= 0 {
		seg = norm[:idx]
	}
	return strings.ContainsRune(seg, '@')
}

func splitNormAuthorityStart(norm string, spans [][2]int) (int, bool) {
	if urlSchemeWithSlashRe.MatchString(norm) {
		colon := strings.IndexByte(norm, ':')
		return skipAuthoritySlashes(norm, colon+1), true
	}
	if strings.HasPrefix(norm, "//") {
		return skipAuthoritySlashes(norm, 2), true
	}
	if start, ok := leadingTemplateAuthorityStart(norm, spans); ok {
		return start, true
	}
	if norm != "" && !strings.ContainsRune(`/?#\`, rune(norm[0])) {
		seg := norm
		if idx := strings.IndexAny(norm, `/?#\`); idx >= 0 {
			seg = norm[:idx]
		}
		if strings.ContainsRune(seg, '@') {
			return 0, true
		}
	}
	return 0, false
}

// extractURLUserinfo inspects the URL authority directly while treating
// balanced {{...}} template spans as opaque atoms, and also checks url.Parse on
// the template-neutralized form.
func extractURLUserinfo(raw string) (stripped, user, pass string, hasUser bool) {
	trimmed := strings.TrimSpace(raw)
	norm, spans := neutralizeTemplates(trimmed)
	if authStart, ok := splitNormAuthorityStart(norm, spans); ok {
		if stripped, user, pass, hasUser = extractNormAuthorityUserinfo(trimmed, norm, spans, authStart); hasUser {
			return stripped, user, pass, true
		}
	}
	if u, err := url.Parse(norm); err == nil && u.User != nil {
		user = u.User.Username()
		pass, _ = u.User.Password()
		u.User = nil
		return u.String(), user, pass, true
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

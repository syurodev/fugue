package apiclient

import (
	"net/url"
	"regexp"
	"strings"
	"unicode"
	"unicode/utf8"
)

var urlSchemeRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:`)

var urlSchemeWithSlashRe = regexp.MustCompile(`^[A-Za-z][A-Za-z0-9+.-]*:[/\\]`)

func isURLSlash(c byte) bool {
	return c == '/' || c == '\\'
}

func isStrippedRune(r rune) bool {
	return unicode.IsControl(r) || unicode.Is(unicode.Cf, r)
}

// stripControls drops control/format runes. curl drops them before it looks
// at the URL. Real curl refuses a URL that contains them; stripping is our
// deliberate, safer choice, so a template such as {{A\x10}} counts as {{A}}.
// For each byte of the result it also returns the [start, end] byte span of
// the source rune in s.
func stripControls(s string) (clean string, spans [][2]int) {
	var b strings.Builder
	b.Grow(len(s))
	spans = make([][2]int, 0, len(s))
	for i := 0; i < len(s); {
		r, size := utf8.DecodeRuneInString(s[i:])
		if isStrippedRune(r) {
			i += size
			continue
		}
		for k := range size {
			b.WriteByte(s[i+k])
			spans = append(spans, [2]int{i, i + size})
		}
		i += size
	}
	return b.String(), spans
}

// neutralizeValidTemplates strips control/format characters, then replaces
// every valid {{var}} reference (matching varRefValidRe) with repl. It returns
// the normalized string and the [start, end] byte span in s for each byte of
// norm. Stripping comes first so a template that hides a control byte inside
// is still seen as a template.
func neutralizeValidTemplates(s, repl string) (norm string, spans [][2]int) {
	norm, spans, _ = neutralizeTemplatesMask(s, repl)
	return norm, spans
}

// neutralizeTemplatesMask is neutralizeValidTemplates plus a mask that marks
// the bytes of norm that came from a template. Span widths cannot tell: every
// multi-byte rune also spans more than one source byte.
func neutralizeTemplatesMask(s, repl string) (norm string, spans [][2]int, tmpl []bool) {
	clean, cspans := stripControls(s)
	matches := varRefValidRe.FindAllStringIndex(clean, -1)
	var b strings.Builder
	b.Grow(len(clean))
	spans = make([][2]int, 0, len(clean))
	tmpl = make([]bool, 0, len(clean))
	pos := 0
	appendLit := func(from, to int) {
		b.WriteString(clean[from:to])
		spans = append(spans, cspans[from:to]...)
		tmpl = append(tmpl, make([]bool, to-from)...)
	}
	for _, m := range matches {
		appendLit(pos, m[0])
		sp := [2]int{cspans[m[0]][0], cspans[m[1]-1][1]}
		for k := range len(repl) {
			b.WriteByte(repl[k])
			spans = append(spans, sp)
			tmpl = append(tmpl, true)
		}
		pos = m[1]
	}
	appendLit(pos, len(clean))
	return b.String(), spans, tmpl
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
	cleaned, _ := stripControls(strings.TrimSpace(s))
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
	norm, _, tmpl := neutralizeTemplatesMask(trimmed, "a")
	_, ok := leadingTemplateAuthorityStart(norm, tmpl)
	return ok
}

func leadingTemplateAuthorityStart(norm string, tmpl []bool) (int, bool) {
	i := leadingTemplateRunEnd(norm, tmpl)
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

func splitNormAuthorityStart(orig, norm string, tmpl []bool) (int, bool) {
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
	if start, ok := leadingTemplateAuthorityStart(norm, tmpl); ok {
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
		if repl == "/" && templateFollowedBySlash(trimmed) {
			// {{base}}/x would become //x: a path, not an authority.
			continue
		}
		norm, spans, tmpl := neutralizeTemplatesMask(trimmed, repl)
		if authStart, ok := splitNormAuthorityStart(trimmed, norm, tmpl); ok {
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

// templateFollowedBySlash reports whether a valid template is directly
// followed by "/" or "\\".
func templateFollowedBySlash(s string) bool {
	clean, _ := stripControls(s)
	for _, m := range varRefValidRe.FindAllStringIndex(clean, -1) {
		if m[1] < len(clean) && isURLSlash(clean[m[1]]) {
			return true
		}
	}
	return false
}

// hasCurlStyleUserinfo is the fail-closed check for forms the splitter above
// cannot take apart. It follows curl: after the optional "scheme:" or leading
// template, every "/" and "\\" is skipped, and the authority ends only at the
// first "/", "?" or "#" (a backslash does not end it). A "@" in that span with
// something before it means curl would send a credential that we would
// otherwise keep in the URL.
//
// Templates expand to "a" (non-empty) first. They also expand to "" for a
// second look, where the slashes around an empty template merge into one run
// ("http://{{E}}/u:PW@h" becomes "http:///u:PW@h"). That expansion refuses
// only when a ":" precedes the "@", which is the password shape. This
// deliberately refuses the rare "https://{{host}}/a:b@c" and accepts
// "https://{{host}}/@me" and "https://{{host}}/a@b".
func hasCurlStyleUserinfo(raw string) bool {
	trimmed := strings.TrimSpace(raw)
	norm, _, tmpl := neutralizeTemplatesMask(trimmed, "a")
	if hasUserinfoBeforeAt(curlAuthority(norm, tmpl), false) {
		return true
	}
	if leadingTemplateSingleSlashCredential(norm, tmpl) {
		return true
	}
	norm, _, tmpl = neutralizeTemplatesMask(trimmed, "")
	if hasUserinfoBeforeAt(curlAuthority(norm, tmpl), true) {
		return true
	}
	// A template can also be a slash: "/{{B}}u:PW\\@h" is "//u:PW\\@h" when
	// B="/", and curl keeps the backslash inside the authority. The "{{base}}/x"
	// shape stays a path (see templateFollowedBySlash).
	if templateFollowedBySlash(trimmed) {
		return false
	}
	norm, _, tmpl = neutralizeTemplatesMask(trimmed, "/")
	return hasUserinfoBeforeAt(curlAuthority(norm, tmpl), false)
}

// leadingTemplateSingleSlashCredential covers "{{t}}/u:PW@h", also with a
// scheme-like literal prefix ("http{{s}}/u:PW@h"). The template may resolve to
// "https:" (or ":"), so curl would see "https:/u:PW@h" and send "u:PW" as
// credentials. It refuses only the password shape: the first path segment has
// a ":" before its "@". "{{base}}/@me" and "{{base}}/a@b" stay accepted.
//
// Deliberately kept: "{{t}}/u%3APWXYZ@h" and "{{t}}/TOKEN@h" (no literal ":"),
// to keep "{{base}}/@me" and "{{base}}/a@b" working; token-shaped values are
// still caught by secrets.Find. Accepted over-refusal: "{{base}}/time:12@utc".
// norm is the "a" expansion with its template mask.
func leadingTemplateSingleSlashCredential(norm string, tmpl []bool) bool {
	i := leadingTemplateRunEnd(norm, tmpl)
	if i == 0 || i >= len(norm) || !isURLSlash(norm[i]) {
		return false
	}
	if i+1 < len(norm) && isURLSlash(norm[i+1]) {
		return false // "//" is handled by curlAuthority
	}
	seg := norm[i+1:]
	if end := strings.IndexAny(seg, "/?#"); end >= 0 {
		seg = seg[:end]
	}
	return hasUserinfoBeforeAt(seg, true)
}

// hasUserinfoBeforeAt is true when the authority has a non-empty userinfo
// (an empty one, as in "//@", carries no credential). With needColon the
// userinfo must also contain ":".
func hasUserinfoBeforeAt(auth string, needColon bool) bool {
	at := strings.LastIndexByte(auth, '@')
	if at <= 0 {
		return false
	}
	return !needColon || strings.ContainsRune(auth[:at], ':')
}

func curlAuthority(norm string, tmpl []bool) string {
	rest := norm
	if loc := urlSchemeRe.FindStringIndex(norm); loc != nil {
		rest = skipSlashRun(norm[loc[1]:])
	} else if i := leadingTemplateRunEnd(norm, tmpl); i > 0 && i+1 < len(norm) && isURLSlash(norm[i]) && isURLSlash(norm[i+1]) {
		// A single slash after a template is a path ("{{base}}/a@b").
		rest = skipSlashRun(norm[i:])
	} else if len(norm) >= 2 && isURLSlash(norm[0]) && isURLSlash(norm[1]) {
		rest = skipSlashRun(norm)
	} else if norm != "" && strings.IndexByte("/?#", norm[0]) >= 0 {
		return ""
	}
	if end := strings.IndexAny(rest, "/?#"); end >= 0 {
		return rest[:end]
	}
	return rest
}

func skipSlashRun(s string) string {
	i := 0
	for i < len(s) && isURLSlash(s[i]) {
		i++
	}
	return s[i:]
}

// leadingTemplateRunEnd is the index of the first slash or backslash when
// everything before it is a scheme-like head built from templates and literal
// scheme characters, and the head ends with a template: "{{t}}", "http{{s}}",
// "ht{{a}}ps{{b}}". Such a template can resolve to ":" or "https:", which
// makes the slashes after it an authority. It is 0 when norm has no such head.
func leadingTemplateRunEnd(norm string, tmpl []bool) int {
	i := 0
	for i < len(norm) && !isURLSlash(norm[i]) {
		if !tmpl[i] && !isASCIILetter(norm[i]) && (i == 0 || strings.IndexByte("0123456789+.-", norm[i]) < 0) {
			return 0
		}
		i++
	}
	if i == 0 || i >= len(norm) || !tmpl[i-1] {
		return 0
	}
	return i
}

const errURLUserinfoUnsupported = "URL userinfo in an unsupported form"

func isASCIILetter(c byte) bool {
	return c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z'
}

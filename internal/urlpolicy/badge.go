package urlpolicy

import (
	"net/netip"
	"net/url"
	"strings"
	"unicode/utf8"
)

// BadgeKind is how a bare link reads as a short badge.
type BadgeKind string

// The badge kinds.
const (
	BadgePullRequest BadgeKind = "pull-request"
	BadgeIssue       BadgeKind = "issue"
	BadgeCommit      BadgeKind = "commit"
	BadgeRepository  BadgeKind = "repository"
	BadgeLinear      BadgeKind = "linear"
	BadgeJira        BadgeKind = "jira"
	BadgeLink        BadgeKind = "link"
)

// Badge is the kind and the short label of a link.
type Badge struct {
	Kind  BadgeKind
	Label string
}

const segmentLimit = 24

// ClassifyBadge reads the badge of an http(s) address; ok is false when the address is not one (mailto, an
// unparsable string, one with credentials). It only reads the address: whether the link may be opened is
// ClassifyLink's call. The host is compared exactly after parsing, so github.com.evil.io is a plain link.
func ClassifyBadge(href string) (Badge, bool) {
	parsed, segments, ok := splitHref(strings.TrimSpace(href))
	if !ok {
		return Badge{}, false
	}
	host := strings.ToLower(parsed.Hostname())
	if !readableHost(host) {
		return Badge{}, false
	}
	// A port or a lookalike host never earns a service badge: it would claim a destination the link lacks.
	if parsed.Port() == "" {
		if badge, found := serviceBadge(host, segments); found {
			return badge, true
		}
	}
	return genericBadge(strings.ToLower(parsed.Host), segments), true
}

// splitHref parses the authority of an http(s) address and splits its path into segments. Only the authority
// goes through the URL parser: a stray "%" in the path is still a link to show.
func splitHref(href string) (*url.URL, []string, bool) {
	scheme, rest, ok := strings.Cut(href, "://")
	scheme = strings.ToLower(scheme)
	if !ok || (scheme != schemeHTTPS && scheme != schemeHTTP) {
		return nil, nil, false
	}
	authority, path := rest, ""
	if end := strings.IndexAny(rest, "/?#"); end >= 0 {
		authority, path = rest[:end], rest[end:]
	}
	if end := strings.IndexAny(path, "?#"); end >= 0 {
		path = path[:end]
	}
	parsed, err := url.Parse(scheme + "://" + authority)
	if err != nil || parsed.User != nil || parsed.Hostname() == "" {
		return nil, nil, false
	}
	var segments []string
	for _, segment := range strings.Split(path, "/") {
		if segment = strings.TrimSpace(segment); segment != "" {
			segments = append(segments, segment)
		}
	}
	return parsed, segments, true
}

// readableHost is true for a host a badge may show as text: ASCII (a Unicode host can pass for another site,
// and only its xn-- form is shown) and not an address in any form (numeric or hex last label, IP literal).
func readableHost(host string) bool {
	if host == "" || strings.ContainsFunc(host, func(r rune) bool { return r > 0x7f }) {
		return false
	}
	if _, err := netip.ParseAddr(host); err == nil {
		return false
	}
	return !numericLabel(host[strings.LastIndexByte(host, '.')+1:])
}

func serviceBadge(host string, segments []string) (Badge, bool) {
	switch {
	case host == "github.com" || host == "www.github.com":
		return githubBadge(segments)
	case host == "linear.app":
		if len(segments) > 2 && segments[1] == "issue" && isTicketKey(segments[2]) {
			return Badge{BadgeLinear, strings.ToUpper(segments[2])}, true
		}
	case isAtlassianSite(host):
		if len(segments) > 1 && segments[0] == "browse" && isTicketKey(segments[1]) {
			return Badge{BadgeJira, strings.ToUpper(segments[1])}, true
		}
	}
	return Badge{}, false
}

func githubBadge(segments []string) (Badge, bool) {
	if len(segments) < 2 || !isGithubName(segments[0]) || !isGithubName(segments[1]) {
		return Badge{}, false
	}
	slug := segments[0] + "/" + segments[1]
	if len(segments) == 2 {
		return Badge{BadgeRepository, slug}, true
	}
	return githubItemBadge(slug, segments[2:])
}

// githubItemBadge reads what follows owner/repo: pull/N (more path allowed), issues/N or commit/SHA.
func githubItemBadge(slug string, rest []string) (Badge, bool) {
	section, id := rest[0], ""
	if len(rest) > 1 {
		id = rest[1]
	}
	exact := len(rest) == 2
	switch {
	case section == "pull" && onlyDigits(id):
		return Badge{BadgePullRequest, slug + "#" + id}, true
	case section == "issues" && exact && onlyDigits(id):
		return Badge{BadgeIssue, slug + "#" + id}, true
	case section == "commit" && exact && isCommitSHA(id):
		return Badge{BadgeCommit, slug + "@" + strings.ToLower(id[:7])}, true
	}
	return Badge{}, false
}

// genericBadge is the label of a page with no badge of its own: the host (with its port), and the last path
// segment when there is one.
func genericBadge(host string, segments []string) Badge {
	host = strings.TrimPrefix(host, "www.")
	if len(segments) == 0 {
		return Badge{BadgeLink, host}
	}
	tail := clip(decodeSegment(segments[len(segments)-1]))
	if len(segments) == 1 {
		return Badge{BadgeLink, host + "/" + tail}
	}
	return Badge{BadgeLink, host + "/…/" + tail}
}

func decodeSegment(segment string) string {
	if decoded, err := url.PathUnescape(segment); err == nil && utf8.ValidString(decoded) {
		return decoded
	}
	return segment
}

func clip(text string) string {
	runes := []rune(text)
	if len(runes) <= segmentLimit {
		return text
	}
	return string(runes[:segmentLimit-1]) + "…"
}

func onlyDigits(text string) bool {
	return text != "" && strings.Trim(text, "0123456789") == ""
}

func isGithubName(text string) bool {
	return text != "" && strings.Trim(text, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.-") == ""
}

func isCommitSHA(text string) bool {
	return len(text) >= 7 && len(text) <= 40 && strings.Trim(text, "0123456789abcdefABCDEF") == ""
}

// isTicketKey is a letter, letters or digits, a dash and digits: FUG-123.
func isTicketKey(text string) bool {
	head, tail, ok := strings.Cut(text, "-")
	if !ok || head == "" || !onlyDigits(tail) {
		return false
	}
	first := head[0]
	return (first >= 'a' && first <= 'z' || first >= 'A' && first <= 'Z') &&
		strings.Trim(head, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789") == ""
}

// isAtlassianSite is "<site>.atlassian.net" with a lower-case alphanumeric site that may hold dashes.
func isAtlassianSite(host string) bool {
	site, ok := strings.CutSuffix(host, ".atlassian.net")
	return ok && site != "" && site[0] != '-' && strings.Trim(site, "abcdefghijklmnopqrstuvwxyz0123456789-") == ""
}

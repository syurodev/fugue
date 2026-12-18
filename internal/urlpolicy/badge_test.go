package urlpolicy

import (
	"strings"
	"testing"
)

// The cases of the desktop client's linkBadgeModel.test.ts, one "href | kind | label" per line; a line with
// no kind is a generic link.
const badgeCases = `
https://github.com/GalaxyFinX/non-prod-application-workload/pull/11702 | pull-request | GalaxyFinX/non-prod-application-workload#11702
https://github.com/o/r/pull/11702/files | pull-request | o/r#11702
https://www.github.com/o/r/pull/7#issuecomment-1 | pull-request | o/r#7
https://github.com/o/r/pull/7?diff=split | pull-request | o/r#7
https://github.com/o/r/issues/12 | issue | o/r#12
https://github.com/o/r/issues/12/ | issue | o/r#12
https://github.com/o/r/commit/ABCDEF1234567890abcdef1234567890abcdef12 | commit | o/r@abcdef1
https://github.com/o/r/commit/abc1234#diff | commit | o/r@abc1234
https://github.com/o/r | repository | o/r
https://github.com/o/r/ | repository | o/r
https://github.com/o/r?tab=readme | repository | o/r
https://linear.app/fugue/issue/FUG-123/featdesktop-show-bare-links | linear | FUG-123
https://linear.app/fugue/issue/fug-123 | linear | FUG-123
https://acme.atlassian.net/browse/KEY-12 | jira | KEY-12
https://acme.atlassian.net/browse/KEY-12?focusedCommentId=1 | jira | KEY-12
https://docs.example.com | link | docs.example.com
https://docs.example.com/ | link | docs.example.com
https://www.example.com/guide | link | example.com/guide
https://docs.example.com/guide/setup | link | docs.example.com/…/setup
https://docs.example.com/a/b/c/setup?x=1#top | link | docs.example.com/…/setup
https://docs.example.com/a/b/setup/ | link | docs.example.com/…/setup
https://example.com:8443/x | link | example.com:8443/x
https://example.com/this-is-a-very-long-final-path-segment-name | link | example.com/this-is-a-very-long-fin…
https://example.com/caf%C3%A9 | link | example.com/café
https://example.com/bad%E0%A4%A | link | example.com/bad%E0%A4%A
https://github.com.evil.io/o/r/pull/1 | link | github.com.evil.io/…/1
https://notgithub.com/o/r/pull/1 | link | notgithub.com/…/1
https://evil.io/github.com/o/r/pull/1 | link | evil.io/…/1
https://linear.app.evil.io/fugue/issue/FUG-1 | link | linear.app.evil.io/…/FUG-1
https://atlassian.net/browse/KEY-1 | link | atlassian.net/…/KEY-1
https://acme.atlassian.net.evil.io/browse/KEY-1 | link | acme.atlassian.net.evil.io/…/KEY-1
https://github.com:444/o/r/pull/1 | link | github.com:444/…/1
https://github.com/o/r/pull/abc | link | github.com/…/abc
https://github.com/o/r/commit/xyz | link | github.com/…/xyz
https://github.com/o/r/tree/main | link | github.com/…/main
https://github.com/o | link | github.com/o
https://linear.app/fugue/project/x | link | linear.app/…/x
https://acme.atlassian.net/wiki/spaces/X | link | acme.atlassian.net/…/X
`

func TestClassifyBadge(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(badgeCases), "\n") {
		parts := strings.Split(line, " | ")
		href, kind, label := parts[0], BadgeKind(parts[1]), parts[2]
		got, ok := ClassifyBadge(href)
		if !ok || got.Kind != kind || got.Label != label {
			t.Errorf("ClassifyBadge(%q) = %+v, %v; want %s %q", href, got, ok, kind, label)
		}
	}
}

// The addresses that earn no badge: not http(s), unparsable, or with credentials.
const noBadgeCases = `
mailto:dev@example.test
javascript:alert(1)
file:///etc/passwd
ftp://example.com/x
not a url

/relative/path
https://github.com@evil.io/o/r
`

func TestClassifyBadgeGivesNoneForAnythingButAnHTTPAddress(t *testing.T) {
	t.Parallel()
	for _, href := range append(strings.Split(strings.TrimSpace(noBadgeCases), "\n"), "", "https://user:"+credential+"@github.com/o/r/pull/1") {
		if got, ok := ClassifyBadge(href); ok {
			t.Errorf("ClassifyBadge(%q) = %+v, want none", href, got)
		}
	}
}

// Hosts that would mislead as text: a Unicode look-alike, an address in a numeric or hex form, an IP literal.
const misleadingHosts = `
https://\u0430pple.com/login
https://0x7f.0.0.1/a/b
https://2130706433/a
https://127.1/a
https://1.1.1.1/a
https://[2606:4700::1]/a
https://[::1]/a
`

func TestClassifyBadgeShowsNoMisleadingHost(t *testing.T) {
	t.Parallel()
	for _, line := range strings.Split(strings.TrimSpace(misleadingHosts), "\n") {
		href := strings.NewReplacer("\\u0430", "\u0430").Replace(line)
		if got, ok := ClassifyBadge(href); ok && !strings.HasPrefix(href, "https://xn--") {
			t.Errorf("ClassifyBadge(%q) = %+v, want none", href, got)
		}
	}
	// The punycode form is ASCII and is shown as it is.
	if got, ok := ClassifyBadge("https://xn--pple-43d.com/login"); !ok || got.Label != "xn--pple-43d.com/login" {
		t.Errorf("punycode host: %+v, %v", got, ok)
	}
}

func TestClassifyBadgeIgnoresTheCaseOfTheScheme(t *testing.T) {
	t.Parallel()
	got, ok := ClassifyBadge("HTTPS://GitHub.com/o/r/pull/7")
	if !ok || got.Kind != BadgePullRequest || got.Label != "o/r#7" {
		t.Fatalf("ClassifyBadge = %+v, %v", got, ok)
	}
}

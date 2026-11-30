package workspace

import (
	"path"
	"regexp"
	"sort"
	"strings"
)

// The `@` file mention helpers (FUG-121): which entries of a root's directory
// the composer offers. The names come from the host's ListWorkspaceDir read,
// which confines every path to the root; these helpers only choose among them,
// skipping hidden entries and the ones the root's .gitignore excludes. File
// names and the ignore file's text are untrusted data: they are matched, never
// executed.

// MentionLimit caps the entries one `@` menu offers.
const MentionLimit = 50

// IgnoreFile is the root-relative file the matcher is built from.
const IgnoreFile = ".gitignore"

// Entry is one directory entry the composer may offer.
type Entry struct {
	Name string
	Dir  bool
}

// ignoreRule is one parsed .gitignore line.
type ignoreRule struct {
	re      *regexp.Regexp
	negate  bool
	dirOnly bool
}

// Ignore decides which root-relative paths a .gitignore excludes. The zero
// value excludes nothing.
type Ignore struct{ rules []ignoreRule }

// ParseIgnore reads .gitignore text. Lines it cannot make sense of are
// skipped: an ignore file never fails the menu.
func ParseIgnore(content string) *Ignore {
	ig := &Ignore{}
	for _, line := range strings.Split(content, "\n") {
		if rule, ok := parseIgnoreLine(strings.TrimRight(line, " \t\r")); ok {
			ig.rules = append(ig.rules, rule)
		}
	}
	return ig
}

func parseIgnoreLine(line string) (ignoreRule, bool) {
	if line == "" || strings.HasPrefix(line, "#") {
		return ignoreRule{}, false
	}
	var rule ignoreRule
	if rest, ok := strings.CutPrefix(line, "!"); ok {
		rule.negate, line = true, rest
	}
	if rest, ok := strings.CutSuffix(line, "/"); ok {
		rule.dirOnly, line = true, rest
	}
	anchored := strings.Contains(line, "/")
	line = strings.TrimPrefix(line, "/")
	if line == "" {
		return ignoreRule{}, false
	}
	prefix := "^"
	if !anchored {
		prefix = "^(?:.*/)?"
	}
	re, err := regexp.Compile(prefix + globToRegexp(line) + "$")
	if err != nil {
		return ignoreRule{}, false
	}
	rule.re = re
	return rule, true
}

// globToRegexp translates one gitignore glob: `**` crosses directories, `*`
// and `?` stay inside one name.
func globToRegexp(glob string) string {
	var b strings.Builder
	for i := 0; i < len(glob); i++ {
		switch c := glob[i]; c {
		case '*':
			switch {
			case strings.HasPrefix(glob[i:], "**/"):
				b.WriteString("(?:.*/)?")
				i += 2
			case strings.HasPrefix(glob[i:], "**"):
				b.WriteString(".*")
				i++
			default:
				b.WriteString("[^/]*")
			}
		case '?':
			b.WriteString("[^/]")
		case '[':
			end := strings.IndexByte(glob[i:], ']')
			if end < 0 {
				b.WriteString(`\[`)
				continue
			}
			b.WriteString(glob[i : i+end+1])
			i += end
		default:
			b.WriteString(regexp.QuoteMeta(string(c)))
		}
	}
	return b.String()
}

// Matches reports whether the root-relative path is excluded: it is, when it or
// any directory above it matches a rule, the last matching rule winning.
func (ig *Ignore) Matches(rel string, isDir bool) bool {
	if ig == nil || len(ig.rules) == 0 {
		return false
	}
	segs := strings.Split(strings.Trim(rel, "/"), "/")
	for i := range segs {
		sub := path.Join(segs[:i+1]...)
		dir := isDir || i < len(segs)-1
		if ig.matchOne(sub, dir) {
			return true
		}
	}
	return false
}

func (ig *Ignore) matchOne(rel string, isDir bool) bool {
	ignored := false
	for _, r := range ig.rules {
		if r.dirOnly && !isDir {
			continue
		}
		if r.re.MatchString(rel) {
			ignored = !r.negate
		}
	}
	return ignored
}

// MentionQuery splits what follows an `@` into the directory it browses and the
// name filter. A query that climbs out of the root or names an absolute path is
// refused: ok is false and nothing is read for it.
func MentionQuery(query string) (dir, filter string, ok bool) {
	if strings.HasPrefix(query, "/") || strings.ContainsRune(query, 0) || strings.Contains(query, `\`) {
		return "", "", false
	}
	dir, filter = "", query
	if i := strings.LastIndexByte(query, '/'); i >= 0 {
		dir, filter = query[:i], query[i+1:]
	}
	if filter == ".." {
		return "", "", false
	}
	for _, seg := range strings.Split(dir, "/") {
		if seg == ".." || seg == "." {
			return "", "", false
		}
	}
	return dir, filter, true
}

// FilterEntries picks the entries of dir to offer for filter: not hidden, not
// ignored, names containing the filter, names starting with it first, folders
// before files, at most MentionLimit. The result holds root-relative paths in
// the order to show.
func FilterEntries(dir, filter string, entries []Entry, ig *Ignore) []string {
	lower := strings.ToLower(filter)
	var hits []mentionHit
	for _, e := range entries {
		if hit, ok := matchEntry(dir, lower, filter, e, ig); ok {
			hits = append(hits, hit)
		}
	}
	sort.SliceStable(hits, func(i, j int) bool {
		if hits[i].prefix != hits[j].prefix {
			return hits[i].prefix
		}
		return hits[i].dir && !hits[j].dir
	})
	out := make([]string, 0, min(len(hits), MentionLimit))
	for _, h := range hits {
		if len(out) == MentionLimit {
			break
		}
		if h.dir {
			h.rel += "/"
		}
		out = append(out, h.rel)
	}
	return out
}

type mentionHit struct {
	rel    string
	prefix bool
	dir    bool
}

// matchEntry decides one entry against the lowered filter.
func matchEntry(dir, lower, filter string, e Entry, ig *Ignore) (mentionHit, bool) {
	if strings.HasPrefix(e.Name, ".") && !strings.HasPrefix(filter, ".") {
		return mentionHit{}, false
	}
	name := strings.ToLower(e.Name)
	if !strings.Contains(name, lower) {
		return mentionHit{}, false
	}
	rel := e.Name
	if dir != "" {
		rel = dir + "/" + e.Name
	}
	if ig.Matches(rel, e.Dir) {
		return mentionHit{}, false
	}
	return mentionHit{rel: rel, prefix: strings.HasPrefix(name, lower), dir: e.Dir}, true
}

package workspace

import (
	"io"
	"path/filepath"
	"regexp"
	"strings"
)

// Ignore rules for the file tree and Quick open (file editor §3.1, §5.1). The
// supported subset of gitignore: blank lines and "#" comments, "!" negation, a
// trailing "/" for directories only, a leading or inner "/" anchoring a pattern
// to the directory of its .gitignore, "*", "?", "[...]" classes and "**" in
// whole path segments, "\" escapes, and a .gitignore in every directory (a deeper
// file overrides a shallower one, the last matching rule wins). Not supported:
// the global excludes file, .git/info/exclude and case-insensitive matching.
// The workspace's files.exclude patterns use the same syntax and always win over
// a negation. ".git" is ignored everywhere. Matching is linear-time (RE2), so a
// hostile pattern cannot stall the host.

const (
	ignoreFileName = ".gitignore"
	// ignoreFileMax bounds how much of one .gitignore is read.
	ignoreFileMax = 256 << 10
	// ignoreRulesMax bounds the rules kept from one file.
	ignoreRulesMax = 4000
)

type ignoreRule struct {
	re      *regexp.Regexp
	negate  bool
	dirOnly bool
}

// ignoreLayer is the rules of one .gitignore (or of files.exclude) and the
// slash-separated directory, relative to the root, the rules are anchored to.
type ignoreLayer struct {
	base  string
	rules []ignoreRule
}

// ignoreStack is the layers that apply below one directory, shallow to deep.
type ignoreStack struct {
	exclude ignoreLayer
	layers  []ignoreLayer
}

// verdict is the last matching rule's answer for rel (a path under the layer's
// base); matched is false when no rule matched.
func (l ignoreLayer) verdict(rel string, isDir bool) (ignored, matched bool) {
	if len(l.rules) == 0 {
		return false, false
	}
	sub := rel
	if l.base != "" {
		var under bool
		if sub, under = strings.CutPrefix(rel, l.base+"/"); !under {
			return false, false
		}
	}
	for _, r := range l.rules {
		if r.dirOnly && !isDir || !r.re.MatchString(sub) {
			continue
		}
		ignored, matched = !r.negate, true
	}
	return ignored, matched
}

// ignored reports whether rel (slash-separated, relative to the root) is
// ignored. It does not look at the ancestors of rel: a walker skips an ignored
// directory, and forDir answers for a listed directory's ancestors.
func (s ignoreStack) ignored(rel string, isDir bool) bool {
	for seg := range strings.SplitSeq(rel, "/") {
		if seg == ".git" {
			return true
		}
	}
	if v, ok := s.exclude.verdict(rel, isDir); ok && v {
		return true
	}
	ignored := false
	for _, l := range s.layers {
		if v, ok := l.verdict(rel, isDir); ok {
			ignored = v
		}
	}
	return ignored
}

// with returns the stack plus layer without sharing the layers' backing array.
func (s ignoreStack) with(layer ignoreLayer) ignoreStack {
	if len(layer.rules) == 0 {
		return s
	}
	layers := make([]ignoreLayer, len(s.layers), len(s.layers)+1)
	copy(layers, s.layers)
	layers = append(layers, layer)
	s.layers = layers
	return s
}

// newIgnoreStack is the stack at the root: files.exclude plus the root's own
// .gitignore.
func newIgnoreStack(rootAbs string, exclude []string) ignoreStack {
	st := ignoreStack{exclude: parseIgnore("", strings.Join(exclude, "\n"))}
	return st.with(loadIgnoreLayer(rootAbs, ""))
}

// forDir is the stack that applies to the entries of the directory dirRel, and
// whether the directory itself sits inside an ignored directory (then so does
// everything listed in it).
func (s ignoreStack) forDir(rootAbs, dirRel string) (stack ignoreStack, inIgnored bool) {
	if dirRel == "" || dirRel == "." {
		return s, false
	}
	prefix := ""
	for seg := range strings.SplitSeq(dirRel, "/") {
		prefix = strings.TrimPrefix(prefix+"/"+seg, "/")
		if s.ignored(prefix, true) {
			return s, true
		}
		s = s.with(loadIgnoreLayer(filepath.Join(rootAbs, filepath.FromSlash(prefix)), prefix))
	}
	return s, false
}

// loadIgnoreLayer reads dir's .gitignore; a missing, unreadable or non-regular
// file is no rules.
func loadIgnoreLayer(dirAbs, base string) ignoreLayer {
	f, _, err := openRegular(filepath.Join(dirAbs, ignoreFileName))
	if err != nil {
		return ignoreLayer{}
	}
	defer closeReadOnly(f)
	raw, err := io.ReadAll(io.LimitReader(f, ignoreFileMax))
	if err != nil {
		return ignoreLayer{}
	}
	return parseIgnore(base, string(raw))
}

func parseIgnore(base, text string) ignoreLayer {
	layer := ignoreLayer{base: base}
	for line := range strings.SplitSeq(text, "\n") {
		if len(layer.rules) >= ignoreRulesMax {
			break
		}
		if rule, ok := parseIgnoreLine(line); ok {
			layer.rules = append(layer.rules, rule)
		}
	}
	return layer
}

func parseIgnoreLine(line string) (ignoreRule, bool) {
	line = strings.TrimRight(line, "\r")
	for strings.HasSuffix(line, " ") && !strings.HasSuffix(line, `\ `) {
		line = line[:len(line)-1]
	}
	if line == "" || line[0] == '#' {
		return ignoreRule{}, false
	}
	var rule ignoreRule
	if line[0] == '!' {
		rule.negate, line = true, line[1:]
	}
	if strings.HasSuffix(line, "/") {
		rule.dirOnly, line = true, strings.TrimRight(line, "/")
	}
	anchored := strings.Contains(line, "/")
	line = strings.TrimPrefix(line, "/")
	if line == "" {
		return ignoreRule{}, false
	}
	re, err := regexp.Compile(globToRegexp(line, anchored))
	if err != nil {
		return ignoreRule{}, false
	}
	rule.re = re
	return rule, true
}

// globToRegexp translates one gitignore pattern (without "!" and trailing "/")
// into a regular expression over a slash-separated relative path.
func globToRegexp(p string, anchored bool) string {
	var b strings.Builder
	b.WriteString("^")
	if !anchored {
		b.WriteString("(?:.*/)?")
	}
	for i := 0; i < len(p); {
		i = globToken(&b, p, i)
	}
	b.WriteString("$")
	return b.String()
}

// globToken writes the regular expression of the token at p[i] and returns the
// index after it.
func globToken(b *strings.Builder, p string, i int) int {
	switch c := p[i]; c {
	case '*':
		return globStar(b, p, i)
	case '?':
		b.WriteString("[^/]")
	case '[':
		if end := classEnd(p, i); end > 0 {
			b.WriteString(classRegexp(p[i+1 : end]))
			return end + 1
		}
		b.WriteString(`\[`)
	case '\\':
		if i+1 < len(p) {
			b.WriteString(regexp.QuoteMeta(p[i+1 : i+2]))
			return i + 2
		}
		b.WriteString(`\\`)
	default:
		b.WriteString(regexp.QuoteMeta(string(c)))
	}
	return i + 1
}

// globStar handles "*" and "**" at p[i].
func globStar(b *strings.Builder, p string, i int) int {
	if i+1 >= len(p) || p[i+1] != '*' {
		b.WriteString("[^/]*")
		return i + 1
	}
	end := i + 2
	atStart := i == 0 || p[i-1] == '/'
	switch {
	case atStart && end < len(p) && p[end] == '/':
		b.WriteString("(?:.*/)?")
		return end + 1
	case atStart && end == len(p):
		b.WriteString(".+")
		return end
	}
	b.WriteString("[^/]*")
	return end
}

// classEnd is the index of the "]" closing the class opened at p[i], or -1.
func classEnd(p string, i int) int {
	j := i + 1
	if j < len(p) && (p[j] == '!' || p[j] == '^') {
		j++
	}
	if j < len(p) && p[j] == ']' {
		j++
	}
	for ; j < len(p); j++ {
		if p[j] == '\\' {
			j++
			continue
		}
		if p[j] == ']' {
			return j
		}
	}
	return -1
}

func classRegexp(body string) string {
	if body != "" && body[0] == '!' {
		body = "^" + body[1:]
	}
	return "[" + body + "]"
}

package arch

import (
	"path"
	"regexp"
	"slices"
	"strings"
	"testing"
)

// Rule 10 (FUG-583): cargo, clippy and rustfmt never read a .rs file that no
// module declares, so it would pass every check while it does nothing. Every
// .rs file under the crates is a cargo target or is reached from one by `mod`.

// gpuiRustToken splits Rust into comments, the start of a block comment or a
// raw string, strings, char literals, words and single characters. A lifetime
// falls through to the last two.
var gpuiRustToken = regexp.MustCompile(`//[^\n]*|/\*|[bc]?r#*"|[bc]?"(?s:\\.|[^"\\])*"|b?'(?:\\[^'\n]+|[^\\'\n])'|r#\w+|\w+|\S`)

// gpuiRawStart matches the token that opens a raw string.
var gpuiRawStart = regexp.MustCompile(`^[bc]?r#*"$`)

// gpuiRustTokens returns the tokens of src without comments and char literals.
// A string is one token that starts with a quote.
func gpuiRustTokens(src string) []string {
	var out []string
	for {
		m := gpuiRustToken.FindStringIndex(src)
		if m == nil {
			return out
		}
		token := src[m[0]:m[1]]
		src = src[m[1]:]
		switch {
		case strings.HasPrefix(token, "//"), strings.HasSuffix(token, "'"):
		case token == "/*":
			src = gpuiAfterBlockComment(src)
		case gpuiRawStart.MatchString(token):
			var body string
			body, src, _ = strings.Cut(src, `"`+strings.Repeat("#", strings.Count(token, "#")))
			out = append(out, `"`+body+`"`)
		default:
			out = append(out, token)
		}
	}
}

// gpuiAfterBlockComment is what follows the block comment src is inside of;
// Rust block comments nest.
func gpuiAfterBlockComment(src string) string {
	for depth := 1; depth > 0; {
		closing := strings.Index(src, "*/")
		if closing < 0 {
			return ""
		}
		if opening := strings.Index(src, "/*"); opening >= 0 && opening < closing {
			depth, src = depth+1, src[opening+2:]
			continue
		}
		depth, src = depth-1, src[closing+2:]
	}
	return src
}

// gpuiModDecl is one `mod name;`: the inline modules around it and its #[path].
type gpuiModDecl struct {
	inline []string
	name   string
	path   string
}

// gpuiModScanner walks the tokens of one file.
type gpuiModScanner struct {
	tokens []string
	// braces holds one entry per open brace: the inline module it opens, or "".
	braces []string
	path   string
	found  []gpuiModDecl
}

func (s *gpuiModScanner) at(i int) string {
	if i < len(s.tokens) {
		return s.tokens[i]
	}
	return ""
}

func (s *gpuiModScanner) inline() []string {
	return slices.DeleteFunc(slices.Clone(s.braces), func(b string) bool { return b == "" })
}

// step reads the tokens at i and returns how many it used.
func (s *gpuiModScanner) step(i int) int {
	switch s.at(i) {
	case "path":
		if s.at(i-1) == "[" && s.at(i+1) == "=" {
			s.path = strings.Trim(s.at(i+2), `"`)
			return 3
		}
	case "mod":
		return s.module(i)
	case "{":
		s.braces, s.path = append(s.braces, ""), ""
	case "}":
		s.braces, s.path = s.braces[:max(len(s.braces)-1, 0)], ""
	case ";":
		s.path = ""
	}
	return 1
}

// module reads `mod name;` or `mod name {` at i.
func (s *gpuiModScanner) module(i int) int {
	name := strings.TrimPrefix(s.at(i+1), "r#")
	switch s.at(i + 2) {
	case ";":
		s.found = append(s.found, gpuiModDecl{inline: s.inline(), name: name, path: s.path})
	case "{":
		if s.path != "" {
			name = s.path
		}
		s.braces = append(s.braces, name)
	default:
		return 1
	}
	s.path = ""
	return 3
}

func gpuiModDecls(src string) []gpuiModDecl {
	s := gpuiModScanner{tokens: gpuiRustTokens(src)}
	for i := 0; i < len(s.tokens); i += s.step(i) {
	}
	return s.found
}

// gpuiSource is a .rs file as the compiler loads it: a mod-rs file (a target
// root, mod.rs or a #[path] file) looks for its modules beside itself.
type gpuiSource struct {
	file  string
	modRS bool
}

// gpuiModFiles are the files a declaration in from can stand for.
func gpuiModFiles(from gpuiSource, decl gpuiModDecl) []gpuiSource {
	dir := path.Dir(from.file)
	base := dir
	if !from.modRS {
		base = strings.TrimSuffix(from.file, ".rs")
	}
	nested := path.Join(append([]string{base}, decl.inline...)...)
	if decl.path != "" {
		if len(decl.inline) == 0 {
			nested = dir
		}
		return []gpuiSource{{path.Join(nested, decl.path), true}}
	}
	return []gpuiSource{
		{path.Join(nested, decl.name+".rs"), false},
		{path.Join(nested, decl.name, "mod.rs"), true},
	}
}

// gpuiAutoTarget matches the files cargo builds as targets without a manifest entry.
var gpuiAutoTarget = regexp.MustCompile(`^(build\.rs|src/(lib|main)\.rs|(src/bin|tests|examples|benches)/[^/]+(/main)?\.rs)$`)

// gpuiDeclaredTargets are the paths a manifest gives its targets and build script.
func gpuiDeclaredTargets(manifest map[string]any) []string {
	out := []string{tomlString(tomlTable(manifest, "package"), "build"), tomlString(tomlTable(manifest, "lib"), "path")}
	for _, kind := range []string{"bin", "test", "example", "bench"} {
		list, ok := manifest[kind].([]any)
		if !ok {
			continue
		}
		for _, entry := range list {
			if target, ok := entry.(map[string]any); ok {
				out = append(out, tomlString(target, "path"))
			}
		}
	}
	return slices.DeleteFunc(out, func(p string) bool { return p == "" })
}

// gpuiTargetRoots lists the root files of every target of every crate.
func gpuiTargetRoots(r repo, files []string) ([]gpuiSource, error) {
	crates, err := gpuiCrates(r)
	if err != nil {
		return nil, err
	}
	var out []gpuiSource
	for _, c := range crates {
		manifest, err := parseToml(r, c.dir()+"Cargo.toml")
		if err != nil {
			return nil, err
		}
		for _, p := range gpuiDeclaredTargets(manifest) {
			out = append(out, gpuiSource{path.Join(c.dir(), p), true})
		}
		for _, f := range files {
			if rel, ok := strings.CutPrefix(f, c.dir()); ok && gpuiAutoTarget.MatchString(rel) {
				out = append(out, gpuiSource{f, true})
			}
		}
	}
	return out, nil
}

// gpuiModuleViolations is rule 10.
func gpuiModuleViolations(r repo) ([]string, error) {
	files, err := gpuiRustFiles(r)
	if err != nil {
		return nil, err
	}
	queue, err := gpuiTargetRoots(r, files)
	if err != nil {
		return nil, err
	}
	reached := map[string]bool{}
	for len(queue) > 0 {
		from := queue[0]
		queue = queue[1:]
		if reached[from.file] || !slices.Contains(files, from.file) {
			continue
		}
		reached[from.file] = true
		src, err := r.read(from.file)
		if err != nil {
			return nil, err
		}
		for _, decl := range gpuiModDecls(src) {
			queue = append(queue, gpuiModFiles(from, decl)...)
		}
	}
	var out []string
	for _, f := range files {
		if strings.HasPrefix(f, gpuiCratesDir) && !reached[f] {
			out = append(out, f+": no module declares this file and it is no cargo target, so nothing compiles it")
		}
	}
	return out, nil
}

// gpuiModuleWant lists the orphans of the gpui-modules-bad fixture; every other
// file of it is declared or is a target, and must not be reported.
func gpuiModuleWant() []string {
	orphans := []string{"orphan.rs", "commented.rs", "quoted.rs", "wrong_place.rs", "inner/stray.rs"}
	want := make([]string, 0, len(orphans))
	for _, f := range orphans {
		want = append(want, "crates/ui-kit/src/"+f+": no module declares this file")
	}
	return want
}

// TestGPUIModuleRuleIsExact pins that rule 10 reports the orphans and nothing else.
func TestGPUIModuleRuleIsExact(t *testing.T) {
	t.Parallel()
	got, err := gpuiModuleViolations(fixture("gpui-modules-bad"))
	if err != nil {
		t.Fatal(err)
	}
	if want := gpuiModuleWant(); len(got) != len(want) {
		t.Errorf("rule 10 reported %d files, want %d:\n%s", len(got), len(want), strings.Join(got, "\n"))
	}
}

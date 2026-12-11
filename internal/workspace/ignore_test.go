package workspace

import (
	"os"
	"path/filepath"
	"testing"
)

const (
	ignGoA     = "a.go"
	ignDocsGen = "docs/gen"
)

type ignoreCase struct {
	name  string
	rules string
	path  string
	dir   bool
	want  bool
}

func TestIgnoreRules(t *testing.T) {
	t.Parallel()
	cases := []ignoreCase{
		{"basename anywhere", "*.log", "a/b/x.log", false, true},
		{"basename no match", "*.log", "a/b/x.txt", false, false},
		{"dir only skips file", "build/", "build", false, false},
		{"dir only matches dir", "build/", "pkg/build", true, true},
		{"anchored by slash", "/dist", "dist", true, true},
		{"anchored not nested", "/dist", "a/dist", true, false},
		{"inner slash anchors", ignDocsGen, ignDocsGen, false, true},
		{"inner slash not nested", ignDocsGen, "x/docs/gen", false, false},
		{"negation re-includes", "*.log\n!keep.log", "keep.log", false, false},
		{"negation order", "!keep.log\n*.log", "keep.log", false, true},
		{"double star prefix", "**/tmp/x", "a/b/tmp/x", false, true},
		{"double star prefix root", "**/tmp/x", "tmp/x", false, true},
		{"double star middle", "a/**/z", "a/b/c/z", false, true},
		{"double star middle zero", "a/**/z", "a/z", false, true},
		{"trailing double star", "out/**", "out/x/y", false, true},
		{"trailing double star excludes dir itself", "out/**", "out", true, false},
		{"question mark", "f?.go", "fa.go", false, true},
		{"question mark not slash", "f?.go", "f/.go", false, false},
		{"class", "[ab].txt", "b.txt", false, true},
		{"negated class", "[!ab].txt", "c.txt", false, true},
		{"negated class miss", "[!ab].txt", "a.txt", false, false},
		{"unterminated class is literal", "[ab", "[ab", false, true},
		{"escaped hash", `\#file`, "#file", false, true},
		{"comment", "# *.go", ignGoA, false, false},
		{"blank", "\n\n", ignGoA, false, false},
		{"trailing spaces trimmed", "x.go   ", "x.go", false, true},
		{"escaped trailing space kept", `x\ `, "x ", false, true},
		{"crlf", "x.go\r\n", "x.go", false, true},
		{"star does not cross slash", "a*b", "a/b", false, false},
		{"git dir always", "", ".git/HEAD", false, true},
		{"nested git dir always", "", "sub/.git", true, true},
		{"invalid class dropped", "[z-a].go", ignGoA, false, false},
		{"lone slash dropped", "/", "a", true, false},
		{"literal backslash at end", `a\`, `a\`, false, true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Parallel()
			st := ignoreStack{}.with(parseIgnore("", tc.rules))
			if got := st.ignored(tc.path, tc.dir); got != tc.want {
				t.Fatalf("ignored(%q, dir=%v) with %q = %v, want %v", tc.path, tc.dir, tc.rules, got, tc.want)
			}
		})
	}
}

func TestIgnoreLayerIsRelativeToItsDirectoryAndDeeperWins(t *testing.T) {
	t.Parallel()
	st := ignoreStack{}.with(parseIgnore("", "*.gen.go")).with(parseIgnore("sub", "!keep.gen.go\n/local"))
	for _, tc := range []struct {
		path string
		want bool
	}{
		{"a.gen.go", true},
		{"sub/a.gen.go", true},
		{"sub/keep.gen.go", false},
		{"keep.gen.go", true},
		{"sub/local", true},
		{"local", false},
		{"other/local", false},
	} {
		if got := st.ignored(tc.path, false); got != tc.want {
			t.Errorf("ignored(%q) = %v, want %v", tc.path, got, tc.want)
		}
	}
}

func TestFilesExcludeWinsOverNegation(t *testing.T) {
	t.Parallel()
	st := newIgnoreStack(t.TempDir(), []string{"secret.txt"}).with(parseIgnore("", "!secret.txt"))
	if !st.ignored("secret.txt", false) || !st.ignored("a/secret.txt", false) {
		t.Fatal("files.exclude must win over a .gitignore negation")
	}
}

func TestIgnoreFileLimitsAndUnreadable(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	if got := loadIgnoreLayer(dir, ""); len(got.rules) != 0 {
		t.Fatalf("a missing .gitignore gave %d rules", len(got.rules))
	}
	if err := os.Mkdir(filepath.Join(dir, ignoreFileName), 0o700); err != nil {
		t.Fatal(err)
	}
	if got := loadIgnoreLayer(dir, ""); len(got.rules) != 0 {
		t.Fatal("a directory named .gitignore must give no rules")
	}
	many := make([]byte, 0, 2*ignoreRulesMax*4)
	for range 2 * ignoreRulesMax {
		many = append(many, "a*\n"...)
	}
	if got := parseIgnore("", string(many)); len(got.rules) != ignoreRulesMax {
		t.Fatalf("rules kept = %d, want %d", len(got.rules), ignoreRulesMax)
	}
}

func TestForDirReportsIgnoredAncestors(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "a", "b"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "a", ignoreFileName), []byte("*.tmp\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	base := newIgnoreStack(root, []string{"vendor"})
	st, in := base.forDir(root, "a/b")
	if in || !st.ignored("a/b/x.tmp", false) || st.ignored("a/b/x.go", false) {
		t.Fatal("the nested .gitignore must apply below its directory")
	}
	if _, in := base.forDir(root, "vendor/x"); !in {
		t.Fatal("a directory below an excluded one must report inIgnored")
	}
	if _, in := base.forDir(root, "."); in {
		t.Fatal("the root is never ignored")
	}
}

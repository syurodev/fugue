package workspace

import (
	"slices"
	"testing"
)

func TestIgnoreMatchesGitignoreRules(t *testing.T) {
	t.Parallel()
	ig := ParseIgnore("# build\nbin/\n*.log\n/dist\n!keep.log\nnode_modules\ndocs/**/tmp\n")
	cases := []struct {
		rel  string
		dir  bool
		want bool
	}{
		{"bin", true, true},
		{"bin", false, false}, // "bin/" only matches a directory
		{"debug.log", false, true},
		{"keep.log", false, false},
		{"dist", true, true},
		{"sub/dist", true, false}, // anchored
		{"node_modules/pkg/index.js", false, true},
		{"docs/a/b/tmp", true, true},
		{"main.go", false, false},
	}
	for _, c := range cases {
		if got := ig.Matches(c.rel, c.dir); got != c.want {
			t.Errorf("Matches(%q, dir=%v) = %v, want %v", c.rel, c.dir, got, c.want)
		}
	}
	var none *Ignore
	if none.Matches("x", false) {
		t.Error("a nil Ignore excluded something")
	}
}

func TestMentionQueryRefusesPathsOutsideTheRoot(t *testing.T) {
	t.Parallel()
	for _, q := range []string{"../etc/passwd", "a/../../b", "/etc/passwd", "a/./b", `a\b`, "..", "x\x00y"} {
		if _, _, ok := MentionQuery(q); ok {
			t.Errorf("MentionQuery(%q) accepted a path that leaves the root", q)
		}
	}
	dir, filter, ok := MentionQuery("internal/http/rout")
	if !ok || dir != "internal/http" || filter != "rout" {
		t.Fatalf("MentionQuery = %q, %q, %v", dir, filter, ok)
	}
	if dir, filter, ok = MentionQuery("rout"); !ok || dir != "" || filter != "rout" {
		t.Fatalf("root query = %q, %q, %v", dir, filter, ok)
	}
}

func TestFilterEntriesSkipsHiddenAndIgnoredAndCaps(t *testing.T) {
	t.Parallel()
	entries := []Entry{
		{"router.go", false},
		{"router_test.go", false},
		{"routes", true},
		{".env", false},
		{"build.log", false},
		{"my-router.go", false},
		{"zzz", false},
	}
	got := FilterEntries("internal", "rout", entries, ParseIgnore("*.log"))
	want := []string{"internal/routes/", "internal/router.go", "internal/router_test.go", "internal/my-router.go"}
	if !slices.Equal(got, want) {
		t.Fatalf("FilterEntries = %v, want %v", got, want)
	}
	if got = FilterEntries("", "", entries, nil); slices.Contains(got, ".env") {
		t.Fatal("a hidden entry was offered")
	}
	if got = FilterEntries("", ".e", entries, nil); !slices.Equal(got, []string{".env"}) {
		t.Fatalf("typing a dot should reach hidden entries, got %v", got)
	}
	many := make([]Entry, 0, 80)
	for i := range 80 {
		many = append(many, Entry{Name: "f" + string(rune('a'+i%26)) + string(rune('a'+i/26)), Dir: false})
	}
	if got = FilterEntries("", "f", many, nil); len(got) != MentionLimit {
		t.Fatalf("offered %d entries, want the cap %d", len(got), MentionLimit)
	}
}

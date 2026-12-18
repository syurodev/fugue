package transcript

import (
	"reflect"
	"strings"
	"testing"
)

const fugueMain = "cmd/fugue/main.go:42"

// The cases of the desktop client's data/fileRefs.test.ts.
func TestParseFileRef(t *testing.T) {
	t.Parallel()
	tests := []struct {
		code string
		want FileRef
	}{
		{"desktop/src/kit/PromptComposer.tsx", FileRef{Path: "desktop/src/kit/PromptComposer.tsx"}},
		{fugueMain, FileRef{Path: "cmd/fugue/main.go", Line: 42}},
		{"FileBadge.tsx:10-25", FileRef{Path: "FileBadge.tsx", Line: 10, LineEnd: 25}},
		{"a/b.go:7:13", FileRef{Path: "a/b.go", Line: 7}},
		{"~/.claude/skills/x/SKILL.md", FileRef{Path: "~/.claude/skills/x/SKILL.md"}},
		{"/home/u/repo/main.go:3", FileRef{Path: "/home/u/repo/main.go", Line: 3}},
		{"./scripts/run.sh", FileRef{Path: "./scripts/run.sh"}},
		{"../x/y.ts", FileRef{Path: "../x/y.ts"}},
		{"app/(group)/[id]/page.tsx", FileRef{Path: "app/(group)/[id]/page.tsx"}},
		{"  spaced.go  ", FileRef{Path: "spaced.go"}},
	}
	for _, tc := range tests {
		got, ok := ParseFileRef(tc.code)
		if !ok || got != tc.want {
			t.Fatalf("ParseFileRef(%q) = %+v, %v; want %+v", tc.code, got, ok, tc.want)
		}
	}
	for _, code := range []string{
		"bun run check", "https://example.com/a.ts", "foo(bar).length", "e.g", "1.2.3", "/api/users", "a b/c.go",
		strings.Repeat("x", 600),
	} {
		if got, ok := ParseFileRef(code); ok {
			t.Fatalf("ParseFileRef(%q) = %+v, want none", code, got)
		}
	}
}

func TestParseLineSpec(t *testing.T) {
	t.Parallel()
	tests := map[string][2]int64{"270": {270, 0}, "270-285": {270, 285}, "285-270": {285, 0}, "x": {0, 0}, "": {0, 0}}
	for spec, want := range tests {
		line, end := parseLineSpec(spec)
		if line != want[0] || end != want[1] {
			t.Fatalf("parseLineSpec(%q) = %d, %d; want %v", spec, line, end, want)
		}
	}
}

func TestFindMentions(t *testing.T) {
	t.Parallel()
	text := "look at @src/a.ts:12, and @docs/ please"
	got, more := FindMentions(text, 10)
	want := []Mention{
		{Start: 8, End: 20, FileRef: FileRef{Path: "src/a.ts", Line: 12}},
		{Start: 26, End: 32, FileRef: FileRef{Path: "docs", Folder: true}},
	}
	if more || !reflect.DeepEqual(got, want) {
		t.Fatalf("FindMentions = %+v, %v; want %+v", got, more, want)
	}
	for i := range got {
		if !strings.HasPrefix(text[got[i].Start:got[i].End], "@") {
			t.Fatalf("mention %d range %q does not start at the @", i, text[got[i].Start:got[i].End])
		}
	}
}

func TestFindMentionsLeavesTextThatIsNotAFile(t *testing.T) {
	t.Parallel()
	for _, plain := range []string{"no mentions here", "mail me at a@b.com", "ask @alice", "see @https://x.y/z", "@"} {
		if got, _ := FindMentions(plain, 10); len(got) != 0 {
			t.Fatalf("FindMentions(%q) = %+v, want none", plain, got)
		}
	}
}

func TestFindMentionsEdges(t *testing.T) {
	t.Parallel()
	end, _ := FindMentions("@README.md.", 10)
	if len(end) != 1 || end[0].Start != 0 || end[0].End != 10 || end[0].Path != "README.md" {
		t.Fatalf("a sentence-ending dot is not part of the mention: %+v", end)
	}
	up, _ := FindMentions("@../secret/x.txt", 10)
	if len(up) != 1 || up[0].Path != "../secret/x.txt" {
		t.Fatalf("a traversal-looking word is kept for the host to refuse: %+v", up)
	}
	capped, more := FindMentions("@a/b.go @c/d.go @e/f.go", 2)
	if len(capped) != 2 || !more {
		t.Fatalf("limit 2 gave %d mentions, more=%v", len(capped), more)
	}
}

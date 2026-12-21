package transcript

import (
	"strings"
	"testing"

	"github.com/google/go-cmp/cmp"
)

const gitDiff = `diff --git a/internal/a.go b/internal/a.go
index 1234567..89abcde 100644
--- a/internal/a.go
+++ b/internal/a.go
@@ -1,4 +1,4 @@
 package a
-var x = 1
+var x = 2
 // keep
-// ++ not a header
+// -- not a header either
@@ -20,2 +20,3 @@ func f() {
 	y()
+	z()
 }
\ No newline at end of file
diff --git a/b.txt b/c.txt
similarity index 90%
rename from b.txt
rename to c.txt
--- a/b.txt
+++ b/c.txt
@@ -1 +1 @@
-old
+new
`

func TestParseUnifiedDiffReadsFilesHunksAndNumbers(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff(gitDiff, "fallback")
	if len(files) != 2 {
		t.Fatalf("files = %+v", files)
	}
	first := files[0]
	if first.Path != "internal/a.go" || first.OldPath != "" || first.Added != 3 || first.Removed != 2 || len(first.Hunks) != 2 {
		t.Fatalf("first = %+v", first)
	}
	wantLines := []DiffLine{
		{Kind: DiffContext, Text: "package a", OldLine: 1, NewLine: 1},
		{Kind: DiffDel, Text: "var x = 1", OldLine: 2},
		{Kind: DiffAdd, Text: "var x = 2", NewLine: 2},
		{Kind: DiffContext, Text: "// keep", OldLine: 3, NewLine: 3},
		{Kind: DiffDel, Text: "// ++ not a header", OldLine: 4},
		{Kind: DiffAdd, Text: "// -- not a header either", NewLine: 4},
	}
	if diff := cmp.Diff(wantLines, first.Hunks[0].Lines); diff != "" {
		t.Fatalf("lines differ (-want +got):\n%s", diff)
	}
	if second := first.Hunks[1]; second.OldStart != 20 || second.Lines[1].NewLine != 21 || len(second.Lines) != 3 {
		t.Fatalf("second hunk = %+v", second)
	}
}

func TestParseUnifiedDiffReadsARename(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff(gitDiff, "fallback")
	if files[1].Path != "c.txt" || files[1].OldPath != "b.txt" || files[1].Added != 1 || files[1].Removed != 1 {
		t.Fatalf("renamed = %+v", files[1])
	}
}

func TestParseUnifiedDiffWithoutHunkHeaders(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff("--- a/x.go\n+++ b/x.go\n-old\n+new\n same\n", "fallback")
	if len(files) != 1 || files[0].Path != "x.go" || files[0].Added != 1 || files[0].Removed != 1 {
		t.Fatalf("files = %+v", files)
	}
	for _, line := range files[0].Hunks[0].Lines {
		if line.OldLine != 0 || line.NewLine != 0 {
			t.Fatalf("a headerless diff has no numbers: %+v", line)
		}
	}
	if got := ParseUnifiedDiff("+only\n", "named.go"); len(got) != 1 || got[0].Path != "named.go" {
		t.Fatalf("the fallback path names a diff without headers: %+v", got)
	}
}

func TestParseUnifiedDiffNewAndDeletedFiles(t *testing.T) {
	t.Parallel()
	created := ParseUnifiedDiff("--- /dev/null\n+++ b/new.go\n@@ -0,0 +1,2 @@\n+a\n+b\n", "")
	if len(created) != 1 || created[0].Path != "new.go" || created[0].OldPath != "" || created[0].Added != 2 || created[0].Hunks[0].Lines[1].NewLine != 2 {
		t.Fatalf("created = %+v", created)
	}
	deleted := ParseUnifiedDiff("--- a/old.go\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-a\n-b\n", "")
	if len(deleted) != 1 || deleted[0].Path != "old.go" || deleted[0].Removed != 2 {
		t.Fatalf("deleted = %+v", deleted)
	}
}

func TestParseUnifiedDiffRejectsText(t *testing.T) {
	t.Parallel()
	for _, text := range []string{"", "plain output\nno diff here", "@@ not a header", "index abc..def"} {
		if got := ParseUnifiedDiff(text, "p"); len(got) != 0 {
			t.Errorf("ParseUnifiedDiff(%q) = %+v", text, got)
		}
	}
}

func TestParseUnifiedDiffSurvivesAHostileHeader(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff("@@ -99999999999999999999,5 +1,99999999999999999999 @@\n+a\n"+strings.Repeat("x\n", 3), "p")
	if len(files) != 1 || files[0].Added != 1 {
		t.Fatalf("files = %+v", files)
	}
}

// A hunk whose header counts fewer lines than it has keeps all of them, until a real header.
func TestDiffKeepsLinesPastAnUnderCountingHeader(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff("--- a/x\n+++ b/x\n@@ -1,1 +1,1 @@\n-a\n+b\n+c\n d\n-e\n@@ -9 +9 @@\n-z\n+y\n", "f")
	if len(files) != 1 || len(files[0].Hunks) != 2 || len(files[0].Hunks[0].Lines) != 5 || len(files[0].Hunks[1].Lines) != 2 {
		t.Fatalf("files = %+v", files)
	}
	if files[0].Added != 3 || files[0].Removed != 3 {
		t.Fatalf("added %d removed %d", files[0].Added, files[0].Removed)
	}
}

// A path with spaces in a "diff --git" line is no rename; the path comes from the "---" and "+++" lines.
func TestDiffPathsWithSpacesAreNoRename(t *testing.T) {
	t.Parallel()
	files := ParseUnifiedDiff("diff --git a/my dir/a b.go b/my dir/a b.go\n--- a/my dir/a b.go\n+++ b/my dir/a b.go\n@@ -1 +1 @@\n-a\n+b\n", "f")
	if len(files) != 1 || files[0].Path != "my dir/a b.go" || files[0].OldPath != "" {
		t.Fatalf("files = %+v", files)
	}
	renamed := ParseUnifiedDiff("diff --git a/o.go b/n.go\nrename from o.go\nrename to n.go\n--- a/o.go\n+++ b/n.go\n@@ -1 +1 @@\n-a\n+b\n", "f")
	if len(renamed) != 1 || renamed[0].Path != "n.go" || renamed[0].OldPath != "o.go" {
		t.Fatalf("renamed = %+v", renamed)
	}
}

func FuzzParseUnifiedDiff(f *testing.F) {
	for _, seed := range []string{
		"", gitDiff, diffOut, "--- /dev/null\n+++ b/n\n@@ -0,0 +1 @@\n+x", "@@ -1 +1 @@\n-a\n+b\n\\ No newline", "+a\n-b\n c\n",
		"diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,3 +1,3 @@\n a\n\n-b\n+c",
	} {
		f.Add(seed)
	}
	f.Fuzz(func(t *testing.T, text string) {
		for _, file := range ParseUnifiedDiff(text, "fallback") {
			checkDiffFile(t, &file)
		}
	})
}

// checkDiffFile holds what every parsed file keeps: a path, a hunk, and counts that match its lines.
func checkDiffFile(t *testing.T, file *DiffFile) {
	t.Helper()
	if file.Path == "" || len(file.Hunks) == 0 {
		t.Fatalf("a file without a path or hunks: %+v", file)
	}
	added, removed := 0, 0
	for _, hunk := range file.Hunks {
		for _, line := range hunk.Lines {
			switch line.Kind {
			case DiffAdd:
				added++
			case DiffDel:
				removed++
			case DiffContext:
			default:
				t.Fatalf("line kind %d", line.Kind)
			}
		}
	}
	if added != file.Added || removed != file.Removed {
		t.Fatalf("counts %d/%d, lines %d/%d", file.Added, file.Removed, added, removed)
	}
}

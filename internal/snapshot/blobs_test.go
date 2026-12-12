package snapshot

import (
	"context"
	"errors"
	"strings"
	"testing"
)

const blobA = "a.txt"

func TestFileContentsReadsManyFilesWithTwoProcesses(t *testing.T) {
	t.Parallel()
	_, repo := testEngine(t, Limits{})
	write(t, repo, blobA, "alpha\n")
	write(t, repo, "dir/b with space.txt", "beta\r\nline two")
	write(t, repo, "empty.txt", "")
	write(t, repo, "big.txt", strings.Repeat("x", 4096))
	shot := snap(t, repo, "cp1", SlotBefore)

	paths := []string{blobA, "dir/b with space.txt", "empty.txt", "big.txt", "gone.txt", "../escape", "bad\nname", "dir"}
	got, err := repo.FileContents(context.Background(), shot.Tree, paths, 1024)
	if err != nil || len(got) != len(paths) {
		t.Fatalf("got %d entries for %d paths: %v", len(got), len(paths), err)
	}
	checkBlobs(t, got)

	unbounded, err := repo.FileContents(context.Background(), shot.Tree, []string{"big.txt"}, 0)
	if err != nil || len(unbounded["big.txt"].Content) != 4096 {
		t.Fatalf("unbounded read = %+v, %v", unbounded["big.txt"], err)
	}
}

func checkBlobs(t *testing.T, got map[string]Blob) {
	t.Helper()
	for path, want := range map[string]string{blobA: "alpha\n", "dir/b with space.txt": "beta\r\nline two", "empty.txt": ""} {
		if blob := got[path]; blob.Missing || blob.TooLarge || string(blob.Content) != want {
			t.Errorf("%s = %+v, want %q", path, blob, want)
		}
	}
	if !got["big.txt"].TooLarge || len(got["big.txt"].Content) != 0 {
		t.Errorf("big.txt = %+v, want too large", got["big.txt"])
	}
	for _, path := range []string{"gone.txt", "../escape", "bad\nname", "dir"} {
		if !got[path].Missing {
			t.Errorf("%s = %+v, want missing", path, got[path])
		}
	}
}

func TestFileContentsEdges(t *testing.T) {
	t.Parallel()
	_, repo := testEngine(t, Limits{})
	if _, err := repo.FileContents(context.Background(), "", []string{"a"}, 0); err == nil {
		t.Fatal("an empty tree must be refused")
	}
	write(t, repo, blobA, "alpha\n")
	shot := snap(t, repo, "cp1", SlotBefore)
	got, err := repo.FileContents(context.Background(), shot.Tree, nil, 0)
	if err != nil || len(got) != 0 {
		t.Fatalf("no paths = %v, %v", got, err)
	}
	if _, err := repo.FileContents(context.Background(), shot.Tree, []string{blobA}, 1); err != nil {
		t.Fatalf("a file over the cap is not an error: %v", err)
	}
}

func TestParseBatchRefusesTruncatedOutput(t *testing.T) {
	t.Parallel()
	for _, raw := range []string{"", "abc blob 5\nhi\n", "abc blob x\nhi\n"} {
		if err := parseBatch([]byte(raw), []string{"a"}, map[string]Blob{}); !errors.Is(err, ErrBatchOutput) {
			t.Errorf("parseBatch(%q) = %v, want ErrBatchOutput", raw, err)
		}
	}
	got := map[string]Blob{}
	if err := parseBatch([]byte("abc missing\n"), []string{"a"}, got); err != nil || !got["a"].Missing {
		t.Fatalf("a missing line = %+v, %v", got, err)
	}
}

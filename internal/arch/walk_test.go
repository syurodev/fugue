package arch

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/google/go-cmp/cmp"
)

func TestWalkReadsTheVendorDirectoriesOfTheRustTrees(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	for _, name := range []string{
		"vendor/dep/a.go", "internal/vendor/b.go", "core/src/services/vendor/c.rs", "desktop-gpui/src/vendor/g.rs",
		"testdata/d.go", "web/node_modules/e.ts", ".hidden/f.go",
	} {
		path := filepath.Join(root, filepath.FromSlash(name))
		if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, nil, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	got, err := walkFiles(root)
	if err != nil {
		t.Fatal(err)
	}
	want := []string{"core/src/services/vendor/c.rs", "desktop-gpui/src/vendor/g.rs"}
	if diff := cmp.Diff(want, got); diff != "" {
		t.Errorf("walked files (-want +got):\n%s", diff)
	}
}
